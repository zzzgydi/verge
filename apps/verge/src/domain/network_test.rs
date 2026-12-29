use std::collections::{HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use url::Url;

use super::{
    AppError, Connection, ErrorCode, ProxySnapshot, RuleEntry, RunMode, TAILSCALE_PROXY,
    explain_rule, is_tailnet_ip, is_tailscale_proxy_kind,
};

pub const MAX_CUSTOM_TEST_SITES: usize = 32;
pub const NETWORK_TEST_CACHE_TTL_MS: i64 = 5 * 60 * 1_000;
pub const SITE_PROBE_HISTORY_LIMIT: usize = 12;
pub const MAX_SITE_NAME_CHARS: usize = 48;
pub const MAX_SITE_NAME_BYTES: usize = 128;
pub const MAX_SITE_URL_CHARS: usize = 512;
pub const MAX_SITE_URL_BYTES: usize = 1024;
pub const MAX_IP_PROVIDER_NAME_CHARS: usize = 48;
pub const MAX_IP_PROVIDER_NAME_BYTES: usize = 128;
pub const MAX_IP_PROVIDER_PATH_CHARS: usize = 128;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpProviderKind {
    #[default]
    Auto,
    Cloudflare,
    IpSb,
    IpInfo,
    IpApiCo,
    Ipify,
    Custom,
}

pub const BUILTIN_IP_PROVIDERS: [IpProviderKind; 6] = [
    IpProviderKind::Auto,
    IpProviderKind::Cloudflare,
    IpProviderKind::IpSb,
    IpProviderKind::IpInfo,
    IpProviderKind::IpApiCo,
    IpProviderKind::Ipify,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IpProviderPresetInfo {
    pub kind: IpProviderKind,
    pub label: &'static str,
    pub ipv4_url: Option<&'static str>,
    pub ipv6_url: Option<&'static str>,
    pub format: &'static str,
}

pub fn ip_provider_preset_info(kind: IpProviderKind) -> IpProviderPresetInfo {
    match kind {
        IpProviderKind::Auto => IpProviderPresetInfo {
            kind,
            label: "Auto",
            ipv4_url: None,
            ipv6_url: None,
            format: "auto",
        },
        IpProviderKind::Cloudflare => IpProviderPresetInfo {
            kind,
            label: "Cloudflare",
            ipv4_url: Some("https://1.1.1.1/cdn-cgi/trace"),
            ipv6_url: Some("https://[2606:4700:4700::1111]/cdn-cgi/trace"),
            format: "trace",
        },
        IpProviderKind::IpSb => IpProviderPresetInfo {
            kind,
            label: "ip.sb",
            ipv4_url: Some("https://api.ip.sb/geoip"),
            ipv6_url: Some("https://api-ipv6.ip.sb/geoip"),
            format: "json",
        },
        IpProviderKind::IpInfo => IpProviderPresetInfo {
            kind,
            label: "ipinfo.io",
            ipv4_url: Some("https://ipinfo.io/json"),
            ipv6_url: None,
            format: "json",
        },
        IpProviderKind::IpApiCo => IpProviderPresetInfo {
            kind,
            label: "ipapi.co",
            ipv4_url: Some("https://ipapi.co/json/"),
            ipv6_url: None,
            format: "json",
        },
        IpProviderKind::Ipify => IpProviderPresetInfo {
            kind,
            label: "ipify",
            ipv4_url: Some("https://api4.ipify.org"),
            ipv6_url: Some("https://api6.ipify.org"),
            format: "plain_text",
        },
        IpProviderKind::Custom => IpProviderPresetInfo {
            kind,
            label: "Custom",
            ipv4_url: None,
            ipv6_url: None,
            format: "custom",
        },
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomIpResponseFormat {
    #[default]
    PlainText,
    Json,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomIpFieldMapping {
    pub ip_path: String,
    pub country_path: String,
    pub region_path: String,
    pub city_path: String,
    pub org_path: String,
    pub asn_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_type_path: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomIpProviderConfig {
    pub name: String,
    pub ipv4_url: String,
    pub ipv6_url: String,
    pub format: CustomIpResponseFormat,
    pub mapping: CustomIpFieldMapping,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IpProviderSettings {
    pub active: IpProviderKind,
    pub custom: CustomIpProviderConfig,
}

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

fn default_cache_run_mode() -> RunMode {
    RunMode::Rule
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkTestCacheFingerprint {
    pub profile_id: Option<String>,
    #[serde(default = "default_cache_run_mode")]
    pub run_mode: RunMode,
    pub primary_node: Option<String>,
    pub network_key: String,
    pub ip_provider_json: String,
}

impl Default for NetworkTestCacheFingerprint {
    fn default() -> Self {
        Self {
            profile_id: None,
            run_mode: default_cache_run_mode(),
            primary_node: None,
            network_key: String::new(),
            ip_provider_json: String::new(),
        }
    }
}

impl NetworkTestCacheFingerprint {
    pub fn build(
        profile_id: Option<&str>,
        run_mode: Option<RunMode>,
        primary_node: Option<&str>,
        network_key: &str,
        ip_provider: &IpProviderSettings,
    ) -> Self {
        Self {
            profile_id: profile_id.map(str::to_owned),
            run_mode: run_mode.unwrap_or_else(default_cache_run_mode),
            primary_node: primary_node.map(str::to_owned),
            network_key: network_key.trim().to_owned(),
            ip_provider_json: serde_json::to_string(ip_provider).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkTestCacheFreshness {
    Empty,
    Fresh {
        age_ms: i64,
    },
    StaleWhileRevalidate {
        age_ms: i64,
        fingerprint_changed: bool,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkTestCacheSnapshot {
    pub fingerprint: NetworkTestCacheFingerprint,
    pub updated_at_ms: i64,
    pub direct: OutboundIpPair,
    pub proxy: OutboundIpPair,
    pub multi_source: Vec<MultiSourceProbe>,
    pub sites: Vec<SiteProbeResult>,
}

impl NetworkTestCacheSnapshot {
    pub fn has_data(&self) -> bool {
        self.direct.ipv4.is_some()
            || self.direct.ipv6.is_some()
            || self.direct.error.is_some()
            || self.proxy.ipv4.is_some()
            || self.proxy.ipv6.is_some()
            || self.proxy.error.is_some()
            || !self.multi_source.is_empty()
            || !self.sites.is_empty()
    }

    pub fn evaluate_freshness(
        snapshot: Option<&Self>,
        live_fingerprint: &NetworkTestCacheFingerprint,
        now_ms: i64,
        ttl_ms: i64,
    ) -> NetworkTestCacheFreshness {
        let Some(snapshot) = snapshot.filter(|snap| snap.has_data()) else {
            return NetworkTestCacheFreshness::Empty;
        };
        let raw_age_ms = now_ms.saturating_sub(snapshot.updated_at_ms);
        let fingerprint_changed = snapshot.fingerprint != *live_fingerprint;
        if !fingerprint_changed && raw_age_ms >= 0 && raw_age_ms < ttl_ms {
            NetworkTestCacheFreshness::Fresh { age_ms: raw_age_ms }
        } else {
            NetworkTestCacheFreshness::StaleWhileRevalidate {
                age_ms: raw_age_ms.max(0),
                fingerprint_changed,
            }
        }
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
        ("builtin-claude", "Claude", "https://claude.ai"),
        ("builtin-meta", "Meta", "https://www.meta.com"),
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

fn validate_http_endpoint_url(raw_url: &str, field_name: &str) -> Result<String, AppError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_SITE_URL_CHARS
        || trimmed.len() > MAX_SITE_URL_BYTES
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "{field_name} must be a valid http:// or https:// URL within {MAX_SITE_URL_CHARS} characters"
            ),
        ));
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("{field_name} must be a valid http:// or https:// URL"),
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{field_name} only supports http:// and https:// URLs"),
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{field_name} must include a host"),
        ));
    }
    Ok(trimmed.to_owned())
}

fn validate_optional_dot_path(raw_path: &str, field_name: &str) -> Result<String, AppError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().count() > MAX_IP_PROVIDER_PATH_CHARS
        || trimmed.chars().any(char::is_control)
        || trimmed.split('.').any(|segment| segment.trim().is_empty())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{field_name} must be a valid dot-separated JSON path"),
        ));
    }
    Ok(trimmed.to_owned())
}

pub fn normalize_ip_provider_settings(
    settings: &IpProviderSettings,
) -> Result<IpProviderSettings, AppError> {
    let name = settings.custom.name.trim();
    if name.chars().count() > MAX_IP_PROVIDER_NAME_CHARS
        || name.len() > MAX_IP_PROVIDER_NAME_BYTES
        || name.chars().any(char::is_control)
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "custom IP provider name must be at most 48 characters (128 bytes) without control characters",
        ));
    }

    let ipv4_trimmed = settings.custom.ipv4_url.trim();
    let ipv4_url = if settings.active == IpProviderKind::Custom || !ipv4_trimmed.is_empty() {
        validate_http_endpoint_url(ipv4_trimmed, "ipv4_url")?
    } else {
        String::new()
    };

    let ipv6_trimmed = settings.custom.ipv6_url.trim();
    let ipv6_url = if !ipv6_trimmed.is_empty() {
        validate_http_endpoint_url(ipv6_trimmed, "ipv6_url")?
    } else {
        String::new()
    };

    let ip_path = validate_optional_dot_path(&settings.custom.mapping.ip_path, "ip_path")?;
    if settings.active == IpProviderKind::Custom
        && settings.custom.format == CustomIpResponseFormat::Json
        && ip_path.is_empty()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "ip_path is required when custom IP provider uses JSON format",
        ));
    }

    let country_path =
        validate_optional_dot_path(&settings.custom.mapping.country_path, "country_path")?;
    let region_path =
        validate_optional_dot_path(&settings.custom.mapping.region_path, "region_path")?;
    let city_path = validate_optional_dot_path(&settings.custom.mapping.city_path, "city_path")?;
    let org_path = validate_optional_dot_path(&settings.custom.mapping.org_path, "org_path")?;
    let asn_path = validate_optional_dot_path(&settings.custom.mapping.asn_path, "asn_path")?;
    let ip_type_path = match settings.custom.mapping.ip_type_path.as_deref() {
        Some(raw) => {
            let cleaned = validate_optional_dot_path(raw, "ip_type_path")?;
            (!cleaned.is_empty()).then_some(cleaned)
        }
        None => None,
    };

    Ok(IpProviderSettings {
        active: settings.active,
        custom: CustomIpProviderConfig {
            name: name.to_owned(),
            ipv4_url,
            ipv6_url,
            format: settings.custom.format,
            mapping: CustomIpFieldMapping {
                ip_path,
                country_path,
                region_path,
                city_path,
                org_path,
                asn_path,
                ip_type_path,
            },
        },
    })
}

pub fn validate_ip_provider_settings(settings: &IpProviderSettings) -> Result<(), AppError> {
    normalize_ip_provider_settings(settings).map(|_| ())
}

pub fn extract_json_dot_path(root: &serde_json::Value, path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut current = root;
    for segment in trimmed.split('.') {
        let segment = segment.trim();
        if segment.is_empty() {
            return None;
        }
        current = match current {
            serde_json::Value::Object(map) => map.get(segment)?,
            serde_json::Value::Array(items) => {
                let index: usize = segment.parse().ok()?;
                items.get(index)?
            }
            _ => return None,
        };
    }
    match current {
        serde_json::Value::String(text) => {
            let value = text.trim();
            (!value.is_empty()).then(|| value.to_owned())
        }
        serde_json::Value::Number(num) => Some(num.to_string()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        serde_json::Value::Null | serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            None
        }
    }
}

pub fn parse_plaintext_ip(body: &str) -> Option<String> {
    let trimmed = body.trim().trim_matches('"').trim();
    if trimmed.parse::<IpAddr>().is_ok() {
        return Some(trimmed.to_owned());
    }
    for line in body.lines() {
        let candidate = line.trim().trim_matches('"').trim();
        if candidate.is_empty() {
            continue;
        }
        if candidate.parse::<IpAddr>().is_ok() {
            return Some(candidate.to_owned());
        }
    }
    None
}

fn normalize_asn_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("AS{trimmed}"));
    }
    if let Some(prefix) = trimmed.get(..2)
        && let Some(digits) = trimmed.get(2..)
        && !digits.is_empty()
        && prefix.eq_ignore_ascii_case("AS")
        && digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(trimmed.to_ascii_uppercase());
    }
    Some(trimmed.to_owned())
}

fn split_asn_prefix(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if let Some((first, rest)) = trimmed.split_once(' ')
        && let Some(prefix) = first.get(..2)
        && let Some(digits) = first.get(2..)
        && !digits.is_empty()
        && prefix.eq_ignore_ascii_case("AS")
        && digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        let org = rest.trim();
        return (
            Some(first.to_ascii_uppercase()),
            (!org.is_empty()).then(|| org.to_owned()),
        );
    }
    (None, Some(trimmed.to_owned()))
}

pub fn parse_custom_ip_response(
    body: &str,
    format: CustomIpResponseFormat,
    mapping: &CustomIpFieldMapping,
) -> Result<IpEndpointInfo, AppError> {
    match format {
        CustomIpResponseFormat::PlainText => {
            let ip = parse_plaintext_ip(body).ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    "custom plaintext response did not contain a valid IP address",
                )
            })?;
            Ok(IpEndpointInfo {
                ip,
                ..IpEndpointInfo::default()
            })
        }
        CustomIpResponseFormat::Json => {
            let root: serde_json::Value = serde_json::from_str(body).map_err(|error| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("invalid custom JSON response: {error}"),
                )
            })?;
            let ip = extract_json_dot_path(&root, &mapping.ip_path)
                .filter(|value| value.parse::<IpAddr>().is_ok())
                .ok_or_else(|| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "custom JSON response missing a valid IP at configured ip_path",
                    )
                })?;
            let country_raw = extract_json_dot_path(&root, &mapping.country_path);
            let (country, country_code) = match country_raw {
                Some(value)
                    if value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_alphabetic()) =>
                {
                    (None, Some(value.to_ascii_uppercase()))
                }
                Some(value) => (Some(value), None),
                None => (None, None),
            };
            let city = extract_json_dot_path(&root, &mapping.city_path)
                .or_else(|| extract_json_dot_path(&root, &mapping.region_path));
            let mut asn = extract_json_dot_path(&root, &mapping.asn_path)
                .as_deref()
                .and_then(normalize_asn_string);
            let org_raw = extract_json_dot_path(&root, &mapping.org_path);
            let isp = match (asn.is_none(), org_raw) {
                (true, Some(org)) => {
                    let (parsed_asn, parsed_isp) = split_asn_prefix(&org);
                    asn = parsed_asn;
                    parsed_isp
                }
                (false, Some(org)) => Some(org),
                (_, None) => None,
            };
            Ok(IpEndpointInfo {
                ip,
                country,
                country_code,
                city,
                asn,
                isp,
                latency_ms: None,
                error: None,
            })
        }
    }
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
                    "示例代理.example".into(),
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
            Some("示例代理.example → 自动选择 → 🇸🇬 15 新加坡-专线")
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

    #[test]
    fn validates_ip_provider_settings_for_presets_and_custom_configs() {
        assert!(validate_ip_provider_settings(&IpProviderSettings::default()).is_ok());

        for preset in BUILTIN_IP_PROVIDERS {
            let settings = IpProviderSettings {
                active: preset,
                custom: CustomIpProviderConfig::default(),
            };
            assert!(validate_ip_provider_settings(&settings).is_ok());
        }

        let missing_url = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig::default(),
        };
        assert!(validate_ip_provider_settings(&missing_url).is_err());

        let bad_scheme = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "ftp://example.com/ip".into(),
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&bad_scheme).is_err());

        let bad_v6_url = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://example.com/v4".into(),
                ipv6_url: "not-a-url".into(),
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&bad_v6_url).is_err());

        let json_missing_ip_path = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://api.example.com/ip".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping::default(),
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&json_missing_ip_path).is_err());

        let json_bad_dot_path = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://api.example.com/ip".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "data..ip".into(),
                    ..CustomIpFieldMapping::default()
                },
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&json_bad_dot_path).is_err());

        let valid_custom = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: "  My GeoIP  ".into(),
                ipv4_url: " https://api.example.com/v4 ".into(),
                ipv6_url: " https://api.example.com/v6 ".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: " data.ip ".into(),
                    country_path: " data.country_code ".into(),
                    region_path: " data.region ".into(),
                    city_path: " data.city ".into(),
                    org_path: " data.org ".into(),
                    asn_path: " data.asn ".into(),
                    ip_type_path: Some(" data.company.type ".into()),
                },
            },
        };
        let normalized = normalize_ip_provider_settings(&valid_custom).unwrap();
        assert_eq!(normalized.custom.name, "My GeoIP");
        assert_eq!(normalized.custom.ipv4_url, "https://api.example.com/v4");
        assert_eq!(normalized.custom.ipv6_url, "https://api.example.com/v6");
        assert_eq!(normalized.custom.mapping.ip_path, "data.ip");
        assert_eq!(
            normalized.custom.mapping.ip_type_path.as_deref(),
            Some("data.company.type")
        );

        let blank_ip_type_path = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://api.example.com/v4".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "ip".into(),
                    ip_type_path: Some("   ".into()),
                    ..CustomIpFieldMapping::default()
                },
                ..CustomIpProviderConfig::default()
            },
        };
        assert_eq!(
            normalize_ip_provider_settings(&blank_ip_type_path)
                .unwrap()
                .custom
                .mapping
                .ip_type_path,
            None
        );

        let bad_ip_type_path = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://api.example.com/v4".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "ip".into(),
                    ip_type_path: Some("data..type".into()),
                    ..CustomIpFieldMapping::default()
                },
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&bad_ip_type_path).is_err());

        let oversized_ip_type_path = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                ipv4_url: "https://api.example.com/v4".into(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "ip".into(),
                    ip_type_path: Some("a".repeat(MAX_IP_PROVIDER_PATH_CHARS + 1)),
                    ..CustomIpFieldMapping::default()
                },
                ..CustomIpProviderConfig::default()
            },
        };
        assert!(validate_ip_provider_settings(&oversized_ip_type_path).is_err());
    }

    #[test]
    fn extracts_nested_json_dot_paths_and_array_indices() {
        let root: serde_json::Value = serde_json::json!({
            "data": {
                "ip": "203.0.113.9",
                "asn": 13335,
                "active": true,
                "empty": "   ",
                "items": [
                    { "ip": "198.51.100.1", "city": "Tokyo" },
                    { "ip": "2406:da18::1", "city": "Singapore" }
                ]
            }
        });
        assert_eq!(
            extract_json_dot_path(&root, "data.ip").as_deref(),
            Some("203.0.113.9")
        );
        assert_eq!(
            extract_json_dot_path(&root, "data.asn").as_deref(),
            Some("13335")
        );
        assert_eq!(
            extract_json_dot_path(&root, "data.active").as_deref(),
            Some("true")
        );
        assert_eq!(
            extract_json_dot_path(&root, "data.items.0.ip").as_deref(),
            Some("198.51.100.1")
        );
        assert_eq!(
            extract_json_dot_path(&root, "data.items.1.city").as_deref(),
            Some("Singapore")
        );
        assert_eq!(extract_json_dot_path(&root, "data.items.9.ip"), None);
        assert_eq!(extract_json_dot_path(&root, "data.items.bad.ip"), None);
        assert_eq!(extract_json_dot_path(&root, "data.empty"), None);
        assert_eq!(extract_json_dot_path(&root, ""), None);
        assert_eq!(extract_json_dot_path(&root, "data..ip"), None);
    }

    #[test]
    fn parses_plaintext_and_custom_json_ip_responses() {
        assert_eq!(
            parse_plaintext_ip("  203.0.113.5 \n").as_deref(),
            Some("203.0.113.5")
        );
        assert_eq!(
            parse_plaintext_ip("\"2406:da18:88a:3304::1\"").as_deref(),
            Some("2406:da18:88a:3304::1")
        );
        assert_eq!(parse_plaintext_ip("<html>nope</html>"), None);

        let plain = parse_custom_ip_response(
            "198.51.100.42\n",
            CustomIpResponseFormat::PlainText,
            &CustomIpFieldMapping::default(),
        )
        .unwrap();
        assert_eq!(plain.ip, "198.51.100.42");
        assert_eq!(plain.country_code, None);

        assert!(
            parse_custom_ip_response(
                "not an ip",
                CustomIpResponseFormat::PlainText,
                &CustomIpFieldMapping::default()
            )
            .is_err()
        );

        let json_body = r#"{
            "data": {
                "endpoints": [{ "addr": "1.1.1.1" }],
                "cc": "au",
                "region": "New South Wales",
                "city": "Sydney",
                "asn": 13335,
                "org": "Cloudflare, Inc."
            }
        }"#;
        let mapping = CustomIpFieldMapping {
            ip_path: "data.endpoints.0.addr".into(),
            country_path: "data.cc".into(),
            region_path: "data.region".into(),
            city_path: "data.city".into(),
            org_path: "data.org".into(),
            asn_path: "data.asn".into(),
            ip_type_path: None,
        };
        let parsed =
            parse_custom_ip_response(json_body, CustomIpResponseFormat::Json, &mapping).unwrap();
        assert_eq!(parsed.ip, "1.1.1.1");
        assert_eq!(parsed.country_code.as_deref(), Some("AU"));
        assert_eq!(parsed.city.as_deref(), Some("Sydney"));
        assert_eq!(parsed.asn.as_deref(), Some("AS13335"));
        assert_eq!(parsed.isp.as_deref(), Some("Cloudflare, Inc."));

        let ipinfo_like = r#"{"ip":"8.8.8.8","country":"United States","region":"California","org":"AS15169 Google LLC"}"#;
        let ipinfo_mapping = CustomIpFieldMapping {
            ip_path: "ip".into(),
            country_path: "country".into(),
            region_path: "region".into(),
            city_path: "city".into(),
            org_path: "org".into(),
            asn_path: String::new(),
            ip_type_path: None,
        };
        let parsed_ipinfo =
            parse_custom_ip_response(ipinfo_like, CustomIpResponseFormat::Json, &ipinfo_mapping)
                .unwrap();
        assert_eq!(parsed_ipinfo.ip, "8.8.8.8");
        assert_eq!(parsed_ipinfo.country.as_deref(), Some("United States"));
        assert_eq!(parsed_ipinfo.country_code, None);
        assert_eq!(parsed_ipinfo.city.as_deref(), Some("California"));
        assert_eq!(parsed_ipinfo.asn.as_deref(), Some("AS15169"));
        assert_eq!(parsed_ipinfo.isp.as_deref(), Some("Google LLC"));
    }

    #[test]
    fn provides_builtin_ip_provider_preset_metadata() {
        let cf = ip_provider_preset_info(IpProviderKind::Cloudflare);
        assert_eq!(cf.ipv4_url, Some("https://1.1.1.1/cdn-cgi/trace"));
        assert_eq!(
            cf.ipv6_url,
            Some("https://[2606:4700:4700::1111]/cdn-cgi/trace")
        );
        assert_eq!(
            ip_provider_preset_info(IpProviderKind::IpSb).ipv4_url,
            Some("https://api.ip.sb/geoip")
        );
        assert_eq!(
            ip_provider_preset_info(IpProviderKind::IpInfo).ipv4_url,
            Some("https://ipinfo.io/json")
        );
        assert_eq!(
            ip_provider_preset_info(IpProviderKind::IpApiCo).ipv4_url,
            Some("https://ipapi.co/json/")
        );
        assert_eq!(
            ip_provider_preset_info(IpProviderKind::Ipify).ipv4_url,
            Some("https://api4.ipify.org")
        );
        assert_eq!(
            ip_provider_preset_info(IpProviderKind::Ipify).ipv6_url,
            Some("https://api6.ipify.org")
        );
    }

    #[test]
    fn asn_prefix_parsing_handles_non_ascii_utf8_without_panicking() {
        assert_eq!(normalize_asn_string("中ASN").as_deref(), Some("中ASN"));
        assert_eq!(normalize_asn_string("é123").as_deref(), Some("é123"));
        assert_eq!(normalize_asn_string("as13335").as_deref(), Some("AS13335"));
        assert_eq!(normalize_asn_string("13335").as_deref(), Some("AS13335"));

        assert_eq!(
            split_asn_prefix("中123 中国电信"),
            (None, Some("中123 中国电信".to_owned()))
        );
        assert_eq!(
            split_asn_prefix("é123 Provider"),
            (None, Some("é123 Provider".to_owned()))
        );
        assert_eq!(
            split_asn_prefix("as13335 Cloudflare"),
            (Some("AS13335".to_owned()), Some("Cloudflare".to_owned()))
        );

        let mapping = CustomIpFieldMapping {
            ip_path: "ip".into(),
            asn_path: "asn".into(),
            org_path: "org".into(),
            ..CustomIpFieldMapping::default()
        };
        let parsed = parse_custom_ip_response(
            r#"{"ip":"203.0.113.10","asn":"中ASN","org":"é123 运营商"}"#,
            CustomIpResponseFormat::Json,
            &mapping,
        )
        .unwrap();
        assert_eq!(parsed.asn.as_deref(), Some("中ASN"));
        assert_eq!(parsed.isp.as_deref(), Some("é123 运营商"));
    }

    #[test]
    fn builtin_sites_include_claude_and_meta_in_eight_card_grid() {
        let sites = builtin_network_test_sites();
        assert_eq!(sites.len(), 8);
        assert!(sites.iter().all(|site| !site.custom));
        assert!(sites.iter().all(|site| site.id != "builtin-wikipedia"));

        let claude = sites
            .iter()
            .find(|site| site.id == "builtin-claude")
            .expect("Claude must be a built-in test site");
        assert_eq!(claude.name, "Claude");
        assert_eq!(claude.url, "https://claude.ai");

        let meta = sites
            .iter()
            .find(|site| site.id == "builtin-meta")
            .expect("Meta must be a built-in test site");
        assert_eq!(meta.name, "Meta");
        assert_eq!(meta.url, "https://www.meta.com");
    }

    #[test]
    fn network_test_cache_evaluates_empty_fresh_ttl_and_fingerprint_invalidation() {
        let base_provider = IpProviderSettings::default();
        let fp = NetworkTestCacheFingerprint::build(
            Some("daily"),
            Some(RunMode::Rule),
            Some("HK-01"),
            "Wi-Fi · Office",
            &base_provider,
        );
        let now_ms = 1_700_000_000_000_i64;

        // 1. Missing or empty snapshot => Empty.
        assert_eq!(
            NetworkTestCacheSnapshot::evaluate_freshness(
                None,
                &fp,
                now_ms,
                NETWORK_TEST_CACHE_TTL_MS
            ),
            NetworkTestCacheFreshness::Empty
        );
        let empty_snap = NetworkTestCacheSnapshot {
            fingerprint: fp.clone(),
            updated_at_ms: now_ms,
            ..NetworkTestCacheSnapshot::default()
        };
        assert_eq!(
            NetworkTestCacheSnapshot::evaluate_freshness(
                Some(&empty_snap),
                &fp,
                now_ms,
                NETWORK_TEST_CACHE_TTL_MS
            ),
            NetworkTestCacheFreshness::Empty
        );

        // 2. Populated snapshot within 5-minute TTL and matching fingerprint => Fresh.
        let mut snap = NetworkTestCacheSnapshot {
            fingerprint: fp.clone(),
            updated_at_ms: now_ms - 120_000,
            direct: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "203.0.113.10".into(),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            ..NetworkTestCacheSnapshot::default()
        };
        assert_eq!(
            NetworkTestCacheSnapshot::evaluate_freshness(
                Some(&snap),
                &fp,
                now_ms,
                NETWORK_TEST_CACHE_TTL_MS
            ),
            NetworkTestCacheFreshness::Fresh { age_ms: 120_000 }
        );
        snap.updated_at_ms = now_ms - (NETWORK_TEST_CACHE_TTL_MS - 1);
        assert_eq!(
            NetworkTestCacheSnapshot::evaluate_freshness(
                Some(&snap),
                &fp,
                now_ms,
                NETWORK_TEST_CACHE_TTL_MS
            ),
            NetworkTestCacheFreshness::Fresh {
                age_ms: NETWORK_TEST_CACHE_TTL_MS - 1
            }
        );

        // 3. Age >= 5 minutes => StaleWhileRevalidate (fingerprint unchanged).
        snap.updated_at_ms = now_ms - NETWORK_TEST_CACHE_TTL_MS;
        assert_eq!(
            NetworkTestCacheSnapshot::evaluate_freshness(
                Some(&snap),
                &fp,
                now_ms,
                NETWORK_TEST_CACHE_TTL_MS
            ),
            NetworkTestCacheFreshness::StaleWhileRevalidate {
                age_ms: NETWORK_TEST_CACHE_TTL_MS,
                fingerprint_changed: false,
            }
        );

        // 4. Within TTL, any fingerprint dimension changing => StaleWhileRevalidate.
        snap.updated_at_ms = now_ms - 10_000;
        let variants = [
            NetworkTestCacheFingerprint {
                profile_id: Some("other".into()),
                ..fp.clone()
            },
            NetworkTestCacheFingerprint {
                run_mode: RunMode::Global,
                ..fp.clone()
            },
            NetworkTestCacheFingerprint {
                primary_node: Some("SG-02".into()),
                ..fp.clone()
            },
            NetworkTestCacheFingerprint {
                network_key: "Wi-Fi · Home".into(),
                ..fp.clone()
            },
            NetworkTestCacheFingerprint::build(
                Some("daily"),
                Some(RunMode::Rule),
                Some("HK-01"),
                "Wi-Fi · Office",
                &IpProviderSettings {
                    active: IpProviderKind::Cloudflare,
                    ..IpProviderSettings::default()
                },
            ),
        ];
        for changed_fp in variants {
            assert_eq!(
                NetworkTestCacheSnapshot::evaluate_freshness(
                    Some(&snap),
                    &changed_fp,
                    now_ms,
                    NETWORK_TEST_CACHE_TTL_MS
                ),
                NetworkTestCacheFreshness::StaleWhileRevalidate {
                    age_ms: 10_000,
                    fingerprint_changed: true,
                }
            );
        }

        // 5. Serde roundtrip and #[serde(default)] compatibility.
        let json = serde_json::to_string(&snap).unwrap();
        let decoded: NetworkTestCacheSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snap);
        let fallback: NetworkTestCacheSnapshot = serde_json::from_str("{}").unwrap();
        assert_eq!(fallback, NetworkTestCacheSnapshot::default());
    }
}
