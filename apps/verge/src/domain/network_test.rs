use std::collections::{HashSet, VecDeque};
use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use url::Url;

use super::{
    AppError, Connection, ErrorCode, ProxySnapshot, RuleEntry, RunMode, TAILSCALE_PROXY,
    explain_rule, is_tailnet_ip, is_tailscale_proxy_kind,
};

pub const MAX_CUSTOM_TEST_SITES: usize = 32;
pub const SITE_PROBE_HISTORY_LIMIT: usize = 12;
pub const MAX_SITE_NAME_CHARS: usize = 48;
pub const MAX_SITE_NAME_BYTES: usize = 128;
pub const MAX_SITE_URL_CHARS: usize = 512;
pub const MAX_SITE_URL_BYTES: usize = 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NetworkTestSite {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub custom: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct IpEndpointInfo {
    pub ip: String,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub city: Option<String>,
    pub asn: Option<String>,
    pub isp: Option<String>,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct OutboundIpPair {
    pub ipv4: Option<IpEndpointInfo>,
    pub ipv6: Option<IpEndpointInfo>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct MultiSourceProbe {
    pub name: String,
    pub ip: Option<String>,
    pub location: Option<String>,
    #[serde(default)]
    pub colo: Option<String>,
    pub route_tag: String,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

impl MultiSourceProbe {
    pub fn deterministic_route_tag(&self) -> Option<&str> {
        match self.route_tag.as_str() {
            "DIRECT" | "PROXY" | "TAILSCALE" => Some(self.route_tag.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteRouteKind {
    Direct,
    Proxy,
    Tailscale,
    Rule,
    #[default]
    Unknown,
}

impl SiteRouteKind {
    pub fn is_deterministic(self) -> bool {
        matches!(self, Self::Direct | Self::Proxy | Self::Tailscale)
    }

    pub fn multi_source_tag(self) -> Option<&'static str> {
        match self {
            Self::Direct => Some("DIRECT"),
            Self::Proxy => Some("PROXY"),
            Self::Tailscale => Some("TAILSCALE"),
            Self::Rule | Self::Unknown => None,
        }
    }

    pub fn card_node_label(self, route_label: &str) -> Option<String> {
        match self {
            Self::Proxy | Self::Tailscale => {
                let trimmed = route_label.trim();
                (!trimmed.is_empty() && trimmed != "—").then(|| trimmed.to_owned())
            }
            Self::Direct | Self::Rule | Self::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SiteProbeResult {
    pub site_id: String,
    pub latest_ms: Option<u32>,
    pub ok: bool,
    pub error: Option<String>,
    pub route_kind: SiteRouteKind,
    pub route_label: String,
    pub history_ms: VecDeque<Option<u32>>,
}

impl SiteProbeResult {
    pub fn new(site_id: impl Into<String>) -> Self {
        Self {
            site_id: site_id.into(),
            ..Self::default()
        }
    }

    pub fn push_sample(&mut self, sample: Option<u32>) {
        if self.history_ms.len() >= SITE_PROBE_HISTORY_LIMIT {
            let overflow = self.history_ms.len() + 1 - SITE_PROBE_HISTORY_LIMIT;
            for _ in 0..overflow {
                self.history_ms.pop_front();
            }
        }
        self.history_ms.push_back(sample);
    }

    pub fn record_probe(
        &mut self,
        latency_ms: Option<u32>,
        ok: bool,
        error: Option<String>,
        route_kind: SiteRouteKind,
        route_label: String,
    ) {
        self.latest_ms = if ok { latency_ms } else { None };
        self.ok = ok;
        self.error = error;
        self.route_kind = route_kind;
        self.route_label = route_label;
        self.push_sample(if ok { latency_ms } else { None });
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RouteProbeResult {
    pub target: String,
    pub matched_rule: String,
    pub outbound_chain: String,
    #[serde(default)]
    pub route_kind: SiteRouteKind,
    pub status_code: Option<u16>,
    pub latency_ms: Option<u32>,
    pub error: Option<String>,
}

fn is_reject_chain(chain: &str) -> bool {
    chain.rsplit("→").next().map(str::trim).is_some_and(|leaf| {
        leaf.eq_ignore_ascii_case("REJECT") || leaf.eq_ignore_ascii_case("REJECT-DROP")
    })
}

fn normalize_match_host(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = Url::parse(trimmed)
        && let Some(host) = parsed.host_str()
    {
        return host
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_ascii_lowercase();
    }
    if let Some(bracketed) = trimmed.strip_prefix('[')
        && let Some((host, _)) = bracketed.split_once(']')
    {
        return host.trim().to_ascii_lowercase();
    }
    if trimmed.parse::<Ipv6Addr>().is_ok() {
        return trimmed.to_ascii_lowercase();
    }
    let without_port = match trimmed.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => host,
        _ => trimmed,
    };
    without_port
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn connection_host(connection: &Connection) -> String {
    let host = normalize_match_host(&connection.host);
    if !host.is_empty() {
        return host;
    }
    normalize_match_host(&connection.destination)
}

fn connection_sort_key(connection: &Connection) -> (i64, u32, bool) {
    let (secs, nanos) = chrono::DateTime::parse_from_rfc3339(connection.start.trim())
        .map(|dt| (dt.timestamp(), dt.timestamp_subsec_nanos()))
        .unwrap_or((i64::MIN, 0));
    let is_verge = connection.process.to_ascii_lowercase().contains("verge");
    (secs, nanos, is_verge)
}

fn format_connection_rule(rule: &str, payload: &str) -> String {
    let rule = rule.trim();
    let payload = payload.trim();
    match (rule.is_empty(), payload.is_empty()) {
        (true, _) => String::new(),
        (false, true) => rule.to_owned(),
        (false, false) => format!("{rule}, {payload}"),
    }
}

impl RouteProbeResult {
    pub fn has_deterministic_chain(&self) -> bool {
        let chain = self.outbound_chain.trim();
        if chain.is_empty() || chain == "—" {
            return false;
        }
        self.route_kind.is_deterministic() || is_reject_chain(chain)
    }

    pub fn deterministic_rule(&self) -> Option<&str> {
        if !self.has_deterministic_chain() {
            return None;
        }
        let rule = self.matched_rule.trim();
        if rule.is_empty() || rule == "—" || rule.starts_with("Dynamic") {
            None
        } else {
            Some(rule)
        }
    }

    pub fn deterministic_chain(&self) -> Option<&str> {
        self.has_deterministic_chain()
            .then_some(self.outbound_chain.trim())
    }

    pub fn enrich_from_connections(
        &mut self,
        connections: &[Connection],
        proxies: &ProxySnapshot,
        extra_host: Option<&str>,
    ) -> bool {
        if self.has_deterministic_chain() || connections.is_empty() {
            return false;
        }
        let primary_host = normalize_match_host(&self.target);
        let secondary_host = extra_host
            .map(normalize_match_host)
            .filter(|host| !host.is_empty() && *host != primary_host);

        let find_latest = |target_host: &str| -> Option<&Connection> {
            if target_host.is_empty() {
                return None;
            }
            connections
                .iter()
                .enumerate()
                .filter(|(_, conn)| {
                    conn.chains.iter().any(|entry| !entry.trim().is_empty())
                        && connection_host(conn) == target_host
                })
                .max_by(|(idx_a, a), (idx_b, b)| {
                    connection_sort_key(a)
                        .cmp(&connection_sort_key(b))
                        .then_with(|| idx_a.cmp(idx_b))
                })
                .map(|(_, conn)| conn)
        };

        let Some(matched) =
            find_latest(&primary_host).or_else(|| secondary_host.as_deref().and_then(find_latest))
        else {
            return false;
        };

        let reversed: Vec<String> = matched
            .chains
            .iter()
            .rev()
            .map(|entry| entry.trim().to_owned())
            .filter(|entry| !entry.is_empty())
            .collect();
        if reversed.is_empty() {
            return false;
        }

        let (route_kind, _route_label, outbound_chain) = classify_chain(&reversed, proxies, "");
        self.route_kind = route_kind;
        self.outbound_chain = outbound_chain;
        self.matched_rule = format_connection_rule(&matched.rule, &matched.rule_payload);
        self.has_deterministic_chain()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedRoute {
    pub normalized_target: String,
    pub matched_rule: String,
    pub outbound_chain: String,
    pub route_kind: SiteRouteKind,
    pub route_label: String,
}

pub fn builtin_network_test_sites() -> Vec<NetworkTestSite> {
    [
        (
            "builtin-cloudflare",
            "Cloudflare",
            "https://www.cloudflare.com",
        ),
        ("builtin-github", "GitHub", "https://github.com"),
        (
            "builtin-google",
            "Google",
            "https://www.google.com/generate_204",
        ),
        ("builtin-youtube", "YouTube", "https://www.youtube.com"),
        ("builtin-apple", "Apple", "https://captive.apple.com"),
        ("builtin-openai", "OpenAI", "https://chatgpt.com"),
        (
            "builtin-wikipedia",
            "Wikipedia",
            "https://www.wikipedia.org",
        ),
    ]
    .into_iter()
    .map(|(id, name, url)| NetworkTestSite {
        id: id.into(),
        name: name.into(),
        url: url.into(),
        custom: false,
    })
    .collect()
}

pub fn merged_network_test_sites(custom: &[NetworkTestSite]) -> Vec<NetworkTestSite> {
    let mut sites = builtin_network_test_sites();
    sites.extend(custom.iter().cloned().map(|mut site| {
        site.custom = true;
        site
    }));
    sites
}

pub fn validate_custom_site_input(name: &str, raw_url: &str) -> Result<(String, String), AppError> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty()
        || trimmed_name.chars().count() > MAX_SITE_NAME_CHARS
        || trimmed_name.len() > MAX_SITE_NAME_BYTES
        || trimmed_name.chars().any(char::is_control)
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "site name must be non-empty, at most 48 characters (128 bytes), without control characters",
        ));
    }

    let trimmed_url = raw_url.trim();
    if trimmed_url.is_empty()
        || trimmed_url.chars().count() > MAX_SITE_URL_CHARS
        || trimmed_url.len() > MAX_SITE_URL_BYTES
        || trimmed_url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "site URL must be a valid http:// or https:// URL within 512 characters (1024 bytes)",
        ));
    }

    let parsed = Url::parse(trimmed_url).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            "site URL must be a valid http:// or https:// URL",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "only http:// and https:// URLs are supported",
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "site URL must include a host",
        ));
    }

    Ok((trimmed_name.to_owned(), trimmed_url.to_owned()))
}

pub fn validate_custom_sites(sites: &[NetworkTestSite]) -> Result<Vec<NetworkTestSite>, AppError> {
    if sites.len() > MAX_CUSTOM_TEST_SITES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("at most {MAX_CUSTOM_TEST_SITES} custom test sites are allowed"),
        ));
    }
    let builtin_ids: HashSet<String> = builtin_network_test_sites()
        .into_iter()
        .map(|site| site.id)
        .collect();
    let mut seen_ids = HashSet::with_capacity(sites.len());
    let mut validated = Vec::with_capacity(sites.len());
    for site in sites {
        let id = site.id.trim();
        let valid_id = !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        if !valid_id || builtin_ids.contains(id) || !seen_ids.insert(id.to_owned()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "custom test site id must be unique and valid",
            ));
        }
        let (name, url) = validate_custom_site_input(&site.name, &site.url)?;
        validated.push(NetworkTestSite {
            id: id.to_owned(),
            name,
            url,
            custom: true,
        });
    }
    Ok(validated)
}

pub fn next_custom_site_id(existing: &[NetworkTestSite]) -> String {
    let base = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let mut candidate = format!("custom-{base}");
    let mut suffix = 1u32;
    while existing.iter().any(|site| site.id == candidate) {
        candidate = format!("custom-{base}-{suffix}");
        suffix = suffix.saturating_add(1);
    }
    candidate
}

pub fn site_host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
        .unwrap_or_else(|| {
            url.trim()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .split(['/', '?', '#'])
                .next()
                .unwrap_or(url)
                .to_owned()
        })
}

pub fn site_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into())
}

pub fn format_endpoint_location(info: &IpEndpointInfo) -> Option<String> {
    let city = info
        .city
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let cc = info
        .country_code
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let country = info
        .country
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match (city, cc, country) {
        (Some(city), Some(code), _) => Some(format!("{city}, {}", code.to_ascii_uppercase())),
        (Some(city), None, Some(country)) => Some(format!("{city}, {country}")),
        (Some(city), None, None) => Some(city.to_owned()),
        (None, Some(code), Some(country)) => {
            Some(format!("{country}, {}", code.to_ascii_uppercase()))
        }
        (None, None, Some(country)) => Some(country.to_owned()),
        (None, Some(code), None) => Some(code.to_ascii_uppercase()),
        (None, None, None) => None,
    }
}

pub fn country_flag_emoji(country_code: &str) -> Option<String> {
    let trimmed = country_code.trim();
    if trimmed.len() != 2 || !trimmed.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let first = char::from_u32(0x1F1E6 + u32::from(bytes[0].to_ascii_uppercase() - b'A'))?;
    let second = char::from_u32(0x1F1E6 + u32::from(bytes[1].to_ascii_uppercase() - b'A'))?;
    let mut flag = String::with_capacity(8);
    flag.push(first);
    flag.push(second);
    Some(flag)
}

pub fn resolve_proxy_chain(proxies: &ProxySnapshot, start: &str) -> Vec<String> {
    let trimmed = start.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut chain = vec![trimmed.to_owned()];
    let mut visited = HashSet::new();
    visited.insert(trimmed.to_owned());
    let mut current = trimmed.to_owned();

    for _ in 0..16 {
        let next = proxies
            .groups
            .iter()
            .find(|group| group.name == current)
            .and_then(|group| group.selected.clone())
            .or_else(|| {
                proxies
                    .proxies
                    .get(&current)
                    .and_then(|details| details.selected.clone())
            });
        let Some(next) = next.filter(|value| !value.trim().is_empty()) else {
            break;
        };
        if !visited.insert(next.clone()) {
            break;
        }
        chain.push(next.clone());
        current = next;
    }
    chain
}

pub fn active_proxy_node_label(proxies: &ProxySnapshot, mode: Option<RunMode>) -> Option<String> {
    let root = if mode == Some(RunMode::Global) {
        proxies
            .groups
            .iter()
            .find(|group| group.name.eq_ignore_ascii_case("GLOBAL"))
            .or_else(|| proxies.groups.first())
    } else {
        proxies
            .groups
            .iter()
            .find(|group| {
                !group.name.eq_ignore_ascii_case("GLOBAL")
                    && group.kind.eq_ignore_ascii_case("Selector")
            })
            .or_else(|| {
                proxies
                    .groups
                    .iter()
                    .find(|group| !group.name.eq_ignore_ascii_case("GLOBAL"))
            })
            .or_else(|| proxies.groups.first())
    }?;
    let chain = resolve_proxy_chain(proxies, &root.name);
    chain.last().cloned()
}

pub fn classify_route(
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
    target: &str,
) -> ResolvedRoute {
    let normalized = super::parse_explain_target(target)
        .map(|(host, _)| host)
        .unwrap_or_else(|_| site_host(target));

    if normalized.ends_with(".ts.net")
        || normalized
            .parse::<Ipv4Addr>()
            .ok()
            .is_some_and(is_tailnet_ip)
    {
        return ResolvedRoute {
            normalized_target: normalized,
            matched_rule: format!("TAILSCALE → {TAILSCALE_PROXY}"),
            outbound_chain: TAILSCALE_PROXY.into(),
            route_kind: SiteRouteKind::Tailscale,
            route_label: TAILSCALE_PROXY.into(),
        };
    }

    if mode == Some(RunMode::Direct) {
        return ResolvedRoute {
            normalized_target: normalized,
            matched_rule: "MODE: DIRECT".into(),
            outbound_chain: "DIRECT".into(),
            route_kind: SiteRouteKind::Direct,
            route_label: "DIRECT".into(),
        };
    }

    if mode == Some(RunMode::Global) {
        let chain = resolve_proxy_chain(proxies, "GLOBAL");
        let (route_kind, route_label, outbound_chain) = classify_chain(&chain, proxies, "GLOBAL");
        return ResolvedRoute {
            normalized_target: normalized,
            matched_rule: "MODE: GLOBAL".into(),
            outbound_chain,
            route_kind,
            route_label,
        };
    }

    match explain_rule(rules, target) {
        Ok(explanation) if explanation.skipped_dynamic_before_match > 0 => {
            let kinds_preview: String = explanation
                .skipped_kinds
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let matched_rule = if kinds_preview.is_empty() {
                "Dynamic rule (Mihomo live)".into()
            } else {
                format!("Dynamic ({kinds_preview})")
            };
            ResolvedRoute {
                normalized_target: explanation.normalized_target,
                matched_rule,
                outbound_chain: String::new(),
                route_kind: SiteRouteKind::Rule,
                route_label: kinds_preview,
            }
        }
        Ok(explanation) if explanation.matched => {
            let proxy_target = explanation.proxy.unwrap_or_else(|| "DIRECT".into());
            let kind = explanation.rule_kind.unwrap_or_else(|| "MATCH".into());
            let payload = explanation.rule_payload.unwrap_or_default();
            let index_suffix = explanation
                .rule_index
                .map(|index| format!(" (#{})", index + 1))
                .unwrap_or_default();
            let matched_rule = if payload.is_empty() {
                format!("{kind} → {proxy_target}{index_suffix}")
            } else {
                format!("{kind}, {payload}{index_suffix}")
            };
            let chain = resolve_proxy_chain(proxies, &proxy_target);
            let (route_kind, route_label, outbound_chain) =
                classify_chain(&chain, proxies, &proxy_target);
            ResolvedRoute {
                normalized_target: explanation.normalized_target,
                matched_rule,
                outbound_chain,
                route_kind,
                route_label,
            }
        }
        Ok(explanation) => ResolvedRoute {
            normalized_target: explanation.normalized_target,
            matched_rule: explanation
                .note
                .unwrap_or_else(|| "No static rule matched".into()),
            outbound_chain: "—".into(),
            route_kind: SiteRouteKind::Unknown,
            route_label: String::new(),
        },
        Err(_) => ResolvedRoute {
            normalized_target: normalized,
            matched_rule: "—".into(),
            outbound_chain: "—".into(),
            route_kind: SiteRouteKind::Unknown,
            route_label: String::new(),
        },
    }
}

fn classify_chain(
    chain: &[String],
    proxies: &ProxySnapshot,
    fallback: &str,
) -> (SiteRouteKind, String, String) {
    let leaf = chain.last().map(String::as_str).unwrap_or(fallback).trim();
    let outbound_chain = if chain.is_empty() {
        fallback.to_owned()
    } else {
        chain.join(" → ")
    };

    if leaf.eq_ignore_ascii_case("DIRECT") {
        return (SiteRouteKind::Direct, "DIRECT".into(), outbound_chain);
    }
    if leaf.eq_ignore_ascii_case("REJECT") || leaf.eq_ignore_ascii_case("REJECT-DROP") {
        return (SiteRouteKind::Unknown, leaf.to_owned(), outbound_chain);
    }
    let is_ts = chain.iter().any(|entry| {
        entry == TAILSCALE_PROXY
            || proxies
                .proxies
                .get(entry)
                .is_some_and(|details| is_tailscale_proxy_kind(&details.kind))
    });
    if is_ts {
        return (SiteRouteKind::Tailscale, leaf.to_owned(), outbound_chain);
    }
    if leaf.is_empty() {
        (SiteRouteKind::Unknown, "—".into(), "—".into())
    } else {
        (SiteRouteKind::Proxy, leaf.to_owned(), outbound_chain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ProxyDetails, ProxyGroup};
    use std::collections::BTreeMap;

    #[test]
    fn validates_custom_site_inputs_and_limits() {
        let (name, url) =
            validate_custom_site_input("  Google ", " https://www.google.com ").unwrap();
        assert_eq!(name, "Google");
        assert_eq!(url, "https://www.google.com");

        assert!(validate_custom_site_input("", "https://www.google.com").is_err());
        assert!(validate_custom_site_input("   ", "https://www.google.com").is_err());
        assert!(validate_custom_site_input("Bad\nName", "https://www.google.com").is_err());
        assert!(validate_custom_site_input("FTP", "ftp://example.com").is_err());
        assert!(validate_custom_site_input("JS", "javascript:alert(1)").is_err());
        assert!(validate_custom_site_input("NoHost", "https://").is_err());
        assert!(validate_custom_site_input("Spaces", "https://example.com/a b").is_err());
        let long_multibyte_name = "测".repeat(45);
        assert!(long_multibyte_name.chars().count() <= MAX_SITE_NAME_CHARS);
        assert!(long_multibyte_name.len() > MAX_SITE_NAME_BYTES);
        assert!(validate_custom_site_input(&long_multibyte_name, "https://example.com").is_err());
        let long_multibyte_url = format!("https://example.com/{}", "测".repeat(350));
        assert!(long_multibyte_url.chars().count() <= MAX_SITE_URL_CHARS);
        assert!(long_multibyte_url.len() > MAX_SITE_URL_BYTES);
        assert!(validate_custom_site_input("LongUrl", &long_multibyte_url).is_err());

        let too_many: Vec<NetworkTestSite> = (0..=MAX_CUSTOM_TEST_SITES)
            .map(|index| NetworkTestSite {
                id: format!("custom-{index}"),
                name: format!("Site {index}"),
                url: format!("https://site{index}.example.com"),
                custom: true,
            })
            .collect();
        assert!(validate_custom_sites(&too_many).is_err());
    }

    #[test]
    fn formats_country_flag_emoji_consistently() {
        assert_eq!(country_flag_emoji("SG").as_deref(), Some("🇸🇬"));
        assert_eq!(country_flag_emoji("cn").as_deref(), Some("🇨🇳"));
        assert_eq!(country_flag_emoji("invalid"), None);
    }

    #[test]
    fn caps_site_probe_history_at_twelve_entries() {
        let mut probe = SiteProbeResult::new("builtin-github");
        for sample in 1..=15 {
            let ms = if sample % 5 == 0 {
                None
            } else {
                Some(sample * 10)
            };
            probe.record_probe(
                ms,
                ms.is_some(),
                None,
                SiteRouteKind::Proxy,
                "Singapore".into(),
            );
        }
        assert_eq!(probe.history_ms.len(), SITE_PROBE_HISTORY_LIMIT);
        assert_eq!(probe.history_ms.front().copied(), Some(Some(40)));
        assert_eq!(probe.history_ms.back().copied(), Some(None));
        assert!(!probe.ok);
        assert_eq!(probe.latest_ms, None);
    }

    #[test]
    fn classifies_direct_proxy_and_tailscale_routes() {
        let rules = vec![
            RuleEntry {
                kind: "DOMAIN-SUFFIX".into(),
                payload: "github.com".into(),
                proxy: "Proxy".into(),
                size: -1,
            },
            RuleEntry {
                kind: "DOMAIN-SUFFIX".into(),
                payload: "apple.com".into(),
                proxy: "DIRECT".into(),
                size: -1,
            },
            RuleEntry {
                kind: "MATCH".into(),
                payload: String::new(),
                proxy: "Proxy".into(),
                size: -1,
            },
        ];
        let mut proxy_map = BTreeMap::new();
        proxy_map.insert(
            TAILSCALE_PROXY.into(),
            ProxyDetails {
                kind: "Tailscale".into(),
                ..Default::default()
            },
        );
        let proxies = ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: Some("Auto".into()),
                    members: vec!["Auto".into()],
                },
                ProxyGroup {
                    name: "Auto".into(),
                    kind: "URLTest".into(),
                    selected: Some("Singapore".into()),
                    members: vec!["Singapore".into()],
                },
            ],
            proxies: proxy_map,
        };

        let gh = classify_route(
            &rules,
            &proxies,
            Some(RunMode::Rule),
            "https://api.github.com",
        );
        assert_eq!(gh.route_kind, SiteRouteKind::Proxy);
        assert_eq!(gh.route_label, "Singapore");
        assert_eq!(gh.outbound_chain, "Proxy → Auto → Singapore");
        assert_eq!(gh.matched_rule, "DOMAIN-SUFFIX, github.com (#1)");

        let apple = classify_route(
            &rules,
            &proxies,
            Some(RunMode::Rule),
            "https://captive.apple.com",
        );
        assert_eq!(apple.route_kind, SiteRouteKind::Direct);
        assert_eq!(apple.route_label, "DIRECT");

        let ts = classify_route(
            &rules,
            &proxies,
            Some(RunMode::Rule),
            "https://nas.tailnet.ts.net",
        );
        assert_eq!(ts.route_kind, SiteRouteKind::Tailscale);
        assert_eq!(ts.route_label, TAILSCALE_PROXY);
    }

    #[test]
    fn classifies_dynamic_rules_honestly_as_live_rule_routing() {
        let rules = vec![
            RuleEntry {
                kind: "RULE-SET".into(),
                payload: "gfw-list".into(),
                proxy: "Proxy".into(),
                size: 5000,
            },
            RuleEntry {
                kind: "GEOIP".into(),
                payload: "CN".into(),
                proxy: "DIRECT".into(),
                size: -1,
            },
            RuleEntry {
                kind: "MATCH".into(),
                payload: String::new(),
                proxy: "DIRECT".into(),
                size: -1,
            },
        ];
        let proxies = ProxySnapshot::default();
        let resolved = classify_route(&rules, &proxies, Some(RunMode::Rule), "https://chatgpt.com");
        assert_eq!(resolved.route_kind, SiteRouteKind::Rule);
        assert_eq!(resolved.route_label, "RULE-SET, GEOIP");
        assert!(resolved.matched_rule.contains("RULE-SET"));
        assert!(resolved.outbound_chain.is_empty());

        let unloaded = classify_route(&[], &proxies, Some(RunMode::Rule), "https://github.com");
        assert_eq!(unloaded.route_kind, SiteRouteKind::Unknown);
        assert!(unloaded.route_label.is_empty());
    }

    #[test]
    fn hides_non_deterministic_route_badges_and_noise_labels() {
        assert!(SiteRouteKind::Direct.is_deterministic());
        assert!(SiteRouteKind::Proxy.is_deterministic());
        assert!(SiteRouteKind::Tailscale.is_deterministic());
        assert!(!SiteRouteKind::Rule.is_deterministic());
        assert!(!SiteRouteKind::Unknown.is_deterministic());

        assert_eq!(SiteRouteKind::Direct.multi_source_tag(), Some("DIRECT"));
        assert_eq!(SiteRouteKind::Proxy.multi_source_tag(), Some("PROXY"));
        assert_eq!(
            SiteRouteKind::Tailscale.multi_source_tag(),
            Some("TAILSCALE")
        );
        assert_eq!(SiteRouteKind::Rule.multi_source_tag(), None);
        assert_eq!(SiteRouteKind::Unknown.multi_source_tag(), None);

        assert_eq!(
            SiteRouteKind::Proxy.card_node_label("Singapore-01"),
            Some("Singapore-01".into())
        );
        assert_eq!(SiteRouteKind::Proxy.card_node_label("—"), None);
        assert_eq!(SiteRouteKind::Direct.card_node_label("DIRECT"), None);
        assert_eq!(SiteRouteKind::Rule.card_node_label("PROCESS-NAME"), None);
        assert_eq!(SiteRouteKind::Unknown.card_node_label(""), None);

        let rule_probe = MultiSourceProbe {
            name: "Cloudflare".into(),
            route_tag: "RULE".into(),
            ..MultiSourceProbe::default()
        };
        assert_eq!(rule_probe.deterministic_route_tag(), None);

        let proxy_probe = MultiSourceProbe {
            name: "IPinfo.io".into(),
            route_tag: "PROXY".into(),
            ..MultiSourceProbe::default()
        };
        assert_eq!(proxy_probe.deterministic_route_tag(), Some("PROXY"));
    }

    #[test]
    fn enriches_dynamic_route_probe_from_mihomo_connections_and_hides_undetermined_placeholders() {
        let proxies = ProxySnapshot::default();
        let mut dynamic_result = RouteProbeResult {
            target: "www.google.com".into(),
            matched_rule: "Dynamic (PROCESS-NAME)".into(),
            outbound_chain: String::new(),
            route_kind: SiteRouteKind::Rule,
            status_code: Some(200),
            latency_ms: Some(95),
            error: None,
        };
        assert!(!dynamic_result.has_deterministic_chain());
        assert_eq!(dynamic_result.deterministic_rule(), None);
        assert_eq!(dynamic_result.deterministic_chain(), None);

        let connections = vec![
            Connection {
                id: "old".into(),
                host: "www.google.com".into(),
                start: "2026-12-25T10:00:00Z".into(),
                rule: "MATCH".into(),
                rule_payload: String::new(),
                chains: vec!["OldNode".into(), "Proxy".into()],
                ..Connection::default()
            },
            Connection {
                id: "latest".into(),
                host: "www.google.com".into(),
                process: "verge-gpui".into(),
                start: "2026-12-25T10:05:00Z".into(),
                rule: "DOMAIN-SUFFIX".into(),
                rule_payload: "google.com".into(),
                chains: vec![
                    "🇸🇬 15 新加坡-专线".into(),
                    "自动选择".into(),
                    "狗狗加速.com".into(),
                ],
                ..Connection::default()
            },
        ];
        assert!(dynamic_result.enrich_from_connections(&connections, &proxies, None));
        assert!(dynamic_result.has_deterministic_chain());
        assert_eq!(dynamic_result.route_kind, SiteRouteKind::Proxy);
        assert_eq!(
            dynamic_result.deterministic_rule(),
            Some("DOMAIN-SUFFIX, google.com")
        );
        assert_eq!(
            dynamic_result.deterministic_chain(),
            Some("狗狗加速.com → 自动选择 → 🇸🇬 15 新加坡-专线")
        );

        let mut static_result = RouteProbeResult {
            target: "www.google.com".into(),
            matched_rule: "DOMAIN-SUFFIX, google.com (#1)".into(),
            outbound_chain: "DIRECT".into(),
            route_kind: SiteRouteKind::Direct,
            status_code: Some(200),
            latency_ms: Some(12),
            error: None,
        };
        assert!(!static_result.enrich_from_connections(&connections, &proxies, None));
        assert_eq!(static_result.deterministic_chain(), Some("DIRECT"));

        let mut redirected = RouteProbeResult {
            target: "google.com".into(),
            matched_rule: "Dynamic (GEOIP)".into(),
            outbound_chain: String::new(),
            route_kind: SiteRouteKind::Rule,
            status_code: Some(200),
            latency_ms: Some(80),
            error: None,
        };
        let direct_conns = vec![Connection {
            id: "redir".into(),
            host: "www.google.com".into(),
            start: "2026-12-25T10:06:00Z".into(),
            rule: "MATCH".into(),
            rule_payload: String::new(),
            chains: vec!["DIRECT".into()],
            ..Connection::default()
        }];
        assert!(redirected.enrich_from_connections(
            &direct_conns,
            &proxies,
            Some("www.google.com")
        ));
        assert_eq!(redirected.route_kind, SiteRouteKind::Direct);
        assert_eq!(redirected.deterministic_chain(), Some("DIRECT"));
        assert_eq!(redirected.deterministic_rule(), Some("MATCH"));
    }
}
