//! Portable settings transfer (`TransferFile` v3).
//!
//! Exports only non-secret portable configuration (`settings`, `network`,
//! `test_sites`, `ip_providers`, `automation`) and strips machine-local or
//! sensitive state such as external controller credentials, Tailscale private
//! topology, and DoH URL credentials/query parameters.
use super::*;
use crate::domain::{
    CoreNetworkSettings, IpProviderSettings, NetworkSceneRule, NetworkTestSite, QuicPolicy,
    SettingsImportPreview, TunConfigSettings, normalize_ip_provider_settings,
    validate_custom_sites, validate_network_scenes,
};
use crate::optimization::FailoverPolicy;

pub const TRANSFER_FILE_VERSION: u32 = 3;

const fn default_active_probes_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableNetwork {
    pub allow_lan: bool,
    pub ipv6: bool,
    pub unified_delay: bool,
    #[serde(default)]
    pub quic_policy: QuicPolicy,
    pub log_level: String,
    pub mixed_port: u16,
    pub dns_override: bool,
    pub dns_yaml: String,
    #[serde(default)]
    pub tun: TunConfigSettings,
}

impl PortableNetwork {
    pub fn from_settings(settings: &CoreNetworkSettings) -> Self {
        Self {
            allow_lan: settings.allow_lan,
            ipv6: settings.ipv6,
            unified_delay: settings.unified_delay,
            quic_policy: settings.quic_policy,
            log_level: settings.log_level.clone(),
            mixed_port: settings.mixed_port,
            dns_override: settings.dns_override,
            dns_yaml: sanitize_portable_dns_yaml(&settings.dns_yaml),
            tun: settings.tun.clone(),
        }
    }

    pub fn apply_to(&self, current: &CoreNetworkSettings) -> CoreNetworkSettings {
        CoreNetworkSettings {
            allow_lan: self.allow_lan,
            ipv6: self.ipv6,
            unified_delay: self.unified_delay,
            quic_policy: self.quic_policy,
            log_level: self.log_level.clone(),
            mixed_port: self.mixed_port,
            dns_override: self.dns_override,
            dns_yaml: sanitize_portable_dns_yaml(&self.dns_yaml),
            external_controller: current.external_controller.clone(),
            tailscale: current.tailscale.clone(),
            tun: self.tun.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PortableAutomation {
    pub observe_enabled: bool,
    #[serde(default = "default_active_probes_enabled")]
    pub active_probes_enabled: bool,
    pub failover_policy: FailoverPolicy,
    #[serde(default)]
    pub network_scenes: Vec<NetworkSceneRule>,
}

impl Default for PortableAutomation {
    fn default() -> Self {
        Self {
            observe_enabled: false,
            active_probes_enabled: default_active_probes_enabled(),
            failover_policy: FailoverPolicy::default(),
            network_scenes: Vec::new(),
        }
    }
}

impl PortableAutomation {
    pub fn validate(&self) -> Result<(), AppError> {
        self.failover_policy.validate()?;
        validate_network_scenes(&self.network_scenes)?;
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableSettingsBundle {
    pub settings: ApplicationSettings,
    pub network: PortableNetwork,
    pub test_sites: Vec<NetworkTestSite>,
    pub ip_providers: IpProviderSettings,
    pub automation: PortableAutomation,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TransferFile {
    version: u32,
    settings: ApplicationSettings,
    network: PortableNetwork,
    test_sites: Vec<NetworkTestSite>,
    ip_providers: IpProviderSettings,
    automation: PortableAutomation,
}

pub fn export_portable_settings(
    settings: &ApplicationSettings,
    network: &CoreNetworkSettings,
    test_sites: &[NetworkTestSite],
    ip_providers: &IpProviderSettings,
    automation: &PortableAutomation,
) -> Result<Vec<u8>, AppError> {
    settings.validate()?;
    network.validate()?;
    let validated_sites = sanitize_portable_test_sites(&validate_custom_sites(test_sites)?);
    let normalized_providers =
        sanitize_portable_ip_providers(&normalize_ip_provider_settings(ip_providers)?);
    automation.validate()?;
    serde_json::to_vec_pretty(&TransferFile {
        version: TRANSFER_FILE_VERSION,
        settings: ApplicationSettings {
            launch_in_tray: false,
            restore_tun_on_startup: false,
            ..settings.clone()
        },
        network: PortableNetwork::from_settings(network),
        test_sites: validated_sites,
        ip_providers: normalized_providers,
        automation: automation.clone(),
    })
    .map_err(storage_error)
}

pub fn parse_portable_settings(bytes: &[u8]) -> Result<PortableSettingsBundle, AppError> {
    let file: TransferFile = serde_json::from_slice(bytes)
        .map_err(|_| AppError::new(ErrorCode::ValidationFailed, "invalid settings import file"))?;
    if file.version != TRANSFER_FILE_VERSION {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "unsupported settings import version",
        ));
    }
    file.settings.validate()?;
    let network = PortableNetwork {
        dns_yaml: sanitize_portable_dns_yaml(&file.network.dns_yaml),
        ..file.network
    };
    network
        .apply_to(&CoreNetworkSettings::default())
        .validate()?;
    let test_sites = sanitize_portable_test_sites(&validate_custom_sites(&file.test_sites)?);
    let ip_providers =
        sanitize_portable_ip_providers(&normalize_ip_provider_settings(&file.ip_providers)?);
    file.automation.validate()?;
    Ok(PortableSettingsBundle {
        settings: file.settings,
        network,
        test_sites,
        ip_providers,
        automation: file.automation,
    })
}

pub fn portable_settings_preview(
    current: &ApplicationSettings,
    network: &CoreNetworkSettings,
    current_test_sites: &[NetworkTestSite],
    current_ip_providers: &IpProviderSettings,
    current_automation: &PortableAutomation,
    bytes: &[u8],
) -> Result<SettingsImportPreview, AppError> {
    let mut incoming = parse_portable_settings(bytes)?;
    incoming.settings.launch_in_tray = incoming.settings.launch_at_login && current.launch_in_tray;
    incoming.settings.restore_tun_on_startup = current.restore_tun_on_startup;
    let mut changes = diff_application_settings(current, &incoming.settings);
    incoming.network.apply_to(network).validate()?;
    append_object_diff(
        &mut changes,
        "network",
        &PortableNetwork::from_settings(network),
        &incoming.network,
    )?;
    let sanitized_current_sites = sanitize_portable_test_sites(current_test_sites);
    if sanitized_current_sites != incoming.test_sites {
        let old = serde_json::to_value(&sanitized_current_sites).map_err(storage_error)?;
        let new = serde_json::to_value(&incoming.test_sites).map_err(storage_error)?;
        changes.push(SettingsFieldChange {
            field: "test_sites".into(),
            old: render_json_value(&old),
            new: render_json_value(&new),
        });
    }
    let sanitized_current_providers = sanitize_portable_ip_providers(current_ip_providers);
    append_object_diff(
        &mut changes,
        "ip_providers",
        &sanitized_current_providers,
        &incoming.ip_providers,
    )?;
    append_object_diff(
        &mut changes,
        "automation",
        current_automation,
        &incoming.automation,
    )?;
    Ok(SettingsImportPreview {
        settings: incoming.settings,
        changes,
    })
}

fn append_object_diff<T: Serialize>(
    changes: &mut Vec<SettingsFieldChange>,
    prefix: &str,
    current: &T,
    incoming: &T,
) -> Result<(), AppError> {
    let old = serde_json::to_value(current).map_err(storage_error)?;
    let new = serde_json::to_value(incoming).map_err(storage_error)?;
    let (Some(old_map), Some(new_map)) = (old.as_object(), new.as_object()) else {
        return Ok(());
    };
    let mut fields: Vec<_> = new_map.iter().collect();
    fields.sort_by_key(|(left, _)| *left);
    for (field, value) in fields {
        if old_map.get(field) != Some(value) {
            changes.push(SettingsFieldChange {
                field: format!("{prefix}.{field}"),
                old: old_map
                    .get(field)
                    .map_or_else(|| "null".into(), render_json_value),
                new: render_json_value(value),
            });
        }
    }
    Ok(())
}

fn is_portable_dns_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "https" | "http" | "tls" | "h3" | "quic" | "doh" | "dot" | "doq"
    )
}

fn is_sensitive_fragment(frag: &str) -> bool {
    let lower = frag.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("key")
        || lower.contains("pass")
        || lower.contains("auth")
}

fn is_standard_dns_path_segment(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "" | "dns-query"
            | "resolve"
            | "query"
            | "doh"
            | "dns"
            | "json"
            | "dns-json"
            | "v1"
            | "v2"
            | "api"
            | "public"
            | "uncensored"
            | "family"
            | "security"
            | "adblock"
            | "strict"
            | "standard"
            | "default"
    )
}

fn is_credential_marker_segment(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "token"
            | "tokens"
            | "key"
            | "keys"
            | "apikey"
            | "api-key"
            | "api_key"
            | "secret"
            | "secrets"
            | "auth"
            | "pass"
            | "password"
            | "profile"
            | "user"
            | "u"
            | "client"
    )
}

fn is_credential_like_dns_segment(segment: &str) -> bool {
    if is_standard_dns_path_segment(segment) {
        return false;
    }
    let lower = segment.to_ascii_lowercase();
    if let Some((lhs, _)) = lower.split_once('=')
        && (lhs.contains("token")
            || lhs.contains("secret")
            || lhs.contains("key")
            || lhs.contains("pass")
            || lhs.contains("auth")
            || lhs.contains("id"))
    {
        return true;
    }
    if lower.contains("token")
        || lower.contains("secret")
        || lower.contains("apikey")
        || lower.contains("api-key")
        || lower.contains("password")
    {
        return true;
    }
    let has_alpha = segment.bytes().any(|b| b.is_ascii_alphabetic());
    let has_digit = segment.bytes().any(|b| b.is_ascii_digit());
    let all_hex_or_dash = segment.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if segment.len() >= 6 && has_alpha && has_digit && all_hex_or_dash {
        return true;
    }
    if segment.len() >= 16 && has_alpha && has_digit {
        return true;
    }
    false
}

fn sanitize_dns_url_path(path: &str) -> Option<String> {
    if path.is_empty() || path == "/" {
        return None;
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return None;
    }
    let mut kept: Vec<&str> = Vec::with_capacity(segments.len());
    let mut changed = false;
    let mut skip_next = false;
    for seg in segments {
        if skip_next {
            skip_next = false;
            changed = true;
            continue;
        }
        if is_credential_marker_segment(seg) {
            changed = true;
            skip_next = true;
            continue;
        }
        if is_credential_like_dns_segment(seg) {
            changed = true;
            continue;
        }
        kept.push(seg);
    }
    if !changed {
        return None;
    }
    if kept.is_empty() {
        Some("/".to_owned())
    } else {
        Some(format!("/{}", kept.join("/")))
    }
}

/// Strips userinfo (`user:pass@`), query strings (`?token=...`), credential-like
/// path segments (e.g., NextDNS/private DoH profile IDs or `/token/<secret>`),
/// and sensitive fragments from DoH/DoT/DoQ URLs while preserving valid Mihomo
/// `#GroupName` routing fragments and clean URLs verbatim.
fn sanitize_portable_dns_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme, _) = trimmed.split_once("://")?;
    if !is_portable_dns_scheme(scheme) {
        return None;
    }
    let Ok(mut parsed) = url::Url::parse(trimmed) else {
        return Some(strip_unparsed_url_auth_and_query(trimmed));
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    let sensitive_fragment = parsed.fragment().is_some_and(is_sensitive_fragment);
    let clean_path = sanitize_dns_url_path(parsed.path());
    if !has_userinfo && !has_query && !sensitive_fragment && clean_path.is_none() {
        return Some(trimmed.to_owned());
    }
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    if let Some(path) = clean_path {
        parsed.set_path(&path);
    }
    if sensitive_fragment {
        parsed.set_fragment(None);
    }
    Some(parsed.into())
}

fn sanitize_portable_endpoint_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(mut parsed) = url::Url::parse(trimmed) else {
        return strip_unparsed_url_auth_and_query(trimmed);
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    let sensitive_fragment = parsed.fragment().is_some_and(is_sensitive_fragment);
    if !has_userinfo && !has_query && !sensitive_fragment {
        return trimmed.to_owned();
    }
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    if sensitive_fragment {
        parsed.set_fragment(None);
    }
    parsed.into()
}

fn sanitize_portable_test_sites(sites: &[NetworkTestSite]) -> Vec<NetworkTestSite> {
    sites
        .iter()
        .map(|site| NetworkTestSite {
            url: sanitize_portable_endpoint_url(&site.url),
            ..site.clone()
        })
        .collect()
}

fn sanitize_portable_ip_providers(providers: &IpProviderSettings) -> IpProviderSettings {
    let mut sanitized = providers.clone();
    sanitized.custom.ipv4_url = sanitize_portable_endpoint_url(&sanitized.custom.ipv4_url);
    sanitized.custom.ipv6_url = sanitize_portable_endpoint_url(&sanitized.custom.ipv6_url);
    sanitized
}

fn strip_unparsed_url_auth_and_query(raw: &str) -> String {
    let without_query = raw.split_once('?').map_or(raw, |(head, _)| head);
    let Some((scheme, rest)) = without_query.split_once("://") else {
        return without_query.to_owned();
    };
    let authority_end = rest.find(['/', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let clean_authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (path_part, frag_part) = match tail.split_once('#') {
        Some((p, f)) if !is_sensitive_fragment(f) => (p, Some(f)),
        Some((p, _)) => (p, None),
        None => (tail, None),
    };
    let clean_path = sanitize_dns_url_path(path_part);
    let effective_path = clean_path.as_deref().unwrap_or(path_part);
    match frag_part {
        Some(f) => format!("{scheme}://{clean_authority}{effective_path}#{f}"),
        None => format!("{scheme}://{clean_authority}{effective_path}"),
    }
}

fn sanitize_dns_string_scalar(text: &str) -> Option<String> {
    if !text.contains("://") {
        return None;
    }
    let trimmed = text.trim();
    if !trimmed.chars().any(char::is_whitespace)
        && let Some(sanitized) = sanitize_portable_dns_url(trimmed)
    {
        return (sanitized != text).then_some(sanitized);
    }
    let sanitized = sanitize_portable_dns_tokens(text);
    (sanitized != text).then_some(sanitized)
}

fn sanitize_dns_yaml_value(value: &mut serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(text) => {
            if let Some(clean) = sanitize_dns_string_scalar(text) {
                *text = clean;
                true
            } else {
                false
            }
        }
        serde_yaml::Value::Sequence(items) => {
            let mut changed = false;
            for item in items {
                changed |= sanitize_dns_yaml_value(item);
            }
            changed
        }
        serde_yaml::Value::Mapping(map) => {
            let mut changed = false;
            let entries: Vec<(serde_yaml::Value, serde_yaml::Value)> =
                std::mem::take(map).into_iter().collect();
            for (mut key, mut val) in entries {
                changed |= sanitize_dns_yaml_value(&mut key);
                changed |= sanitize_dns_yaml_value(&mut val);
                map.insert(key, val);
            }
            changed
        }
        serde_yaml::Value::Tagged(tagged) => sanitize_dns_yaml_value(&mut tagged.value),
        _ => false,
    }
}

fn sanitize_portable_dns_yaml(raw: &str) -> String {
    if raw.trim().is_empty() {
        return raw.to_owned();
    }
    if let Ok(mut parsed) = serde_yaml::from_str::<serde_yaml::Value>(raw) {
        let changed = sanitize_dns_yaml_value(&mut parsed);
        if !changed {
            return raw.to_owned();
        }
        if let Ok(rendered) = serde_yaml::to_string(&parsed) {
            return rendered;
        }
    }
    sanitize_portable_dns_tokens(raw)
}

fn sanitize_portable_dns_tokens(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let mut cursor = 0;
        while cursor < line.len() {
            let rest = &line[cursor..];
            if let Some(delim_idx) = rest.find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '{' | '}')
            }) {
                let token = &rest[..delim_idx];
                if let Some(sanitized) = sanitize_portable_dns_url(token) {
                    out.push_str(&sanitized);
                } else {
                    out.push_str(token);
                }
                let ch = rest[delim_idx..].chars().next().unwrap();
                out.push(ch);
                cursor += delim_idx + ch.len_utf8();
            } else {
                if let Some(sanitized) = sanitize_portable_dns_url(rest) {
                    out.push_str(&sanitized);
                } else {
                    out.push_str(rest);
                }
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        IpProviderKind, NetworkSceneAction, NetworkSceneMatch, RunMode, TailscaleSettings,
    };

    #[test]
    fn portable_v3_roundtrip_covers_all_sections_and_strips_secrets_and_doh_auth() {
        let settings = ApplicationSettings::default();
        let mut network = CoreNetworkSettings {
            mixed_port: 18789,
            quic_policy: QuicPolicy::Smart,
            dns_override: true,
            dns_yaml: "enable: true\nnameserver:\n  - https://alice:s3cr3t@doh.example.com/dns-query?token=leaked#PROXY\n  - https://1.1.1.1/dns-query\n  - https://dns.example.org/dns-query#secret=xyz\n".into(),
            ..Default::default()
        };
        network.external_controller.secret = "private-controller-token".into();
        network.external_controller.enabled = true;
        *network.tailscale = TailscaleSettings::from_inputs("office", "10.20.0.0/16", "").unwrap();

        let test_sites = vec![NetworkTestSite {
            id: "custom-1".into(),
            name: "Claude".into(),
            url: "https://claude.ai".into(),
            custom: true,
        }];
        let ip_providers = IpProviderSettings {
            active: IpProviderKind::Cloudflare,
            ..Default::default()
        };
        let automation = PortableAutomation {
            observe_enabled: true,
            active_probes_enabled: false,
            failover_policy: FailoverPolicy {
                enabled: true,
                target_groups: vec!["PROXY".into()],
                failure_threshold: 3,
                cooldown_secs: 600,
            },
            network_scenes: vec![NetworkSceneRule {
                id: "office-wifi".into(),
                name: "Office".into(),
                enabled: true,
                matcher: NetworkSceneMatch::SsidExact {
                    value: "Corp-5G".into(),
                },
                action: NetworkSceneAction {
                    mode: Some(RunMode::Rule),
                    ..Default::default()
                },
            }],
        };

        let bytes =
            export_portable_settings(&settings, &network, &test_sites, &ip_providers, &automation)
                .unwrap();
        let mut local = settings.clone();
        local.restore_tun_on_startup = true;
        let local_export =
            export_portable_settings(&local, &network, &test_sites, &ip_providers, &automation)
                .unwrap();
        assert_eq!(bytes, local_export);
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("private-controller-token"));
        assert!(!text.contains("external_controller"));
        assert!(!text.contains("10.20.0.0/16"));
        assert!(!text.contains("alice"));
        assert!(!text.contains("s3cr3t"));
        assert!(!text.contains("token=leaked"));
        assert!(!text.contains("secret=xyz"));
        assert!(text.contains("https://doh.example.com/dns-query#PROXY"));
        assert!(text.contains("https://1.1.1.1/dns-query"));
        assert!(text.contains("https://dns.example.org/dns-query"));

        let decoded_json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded_json["version"], TRANSFER_FILE_VERSION);

        let bundle = parse_portable_settings(&bytes).unwrap();
        assert_eq!(bundle.settings, settings);
        assert_eq!(bundle.test_sites, test_sites);
        assert_eq!(bundle.ip_providers, ip_providers);
        assert_eq!(bundle.automation, automation);

        let current_network = CoreNetworkSettings::default();
        let applied = bundle.network.apply_to(&current_network);
        assert_eq!(
            bundle.network.apply_to(&network).tailscale,
            network.tailscale
        );
        assert_eq!(applied.mixed_port, 18789);
        assert_eq!(applied.quic_policy, QuicPolicy::Smart);
        let mut legacy = decoded_json;
        legacy["network"]
            .as_object_mut()
            .unwrap()
            .remove("quic_policy");
        let old = parse_portable_settings(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(old.network.quic_policy, QuicPolicy::Off);
        assert!(applied.dns_override);
        assert_eq!(
            applied.external_controller,
            current_network.external_controller
        );

        let preview = portable_settings_preview(
            &settings,
            &current_network,
            &[],
            &IpProviderSettings::default(),
            &PortableAutomation::default(),
            &bytes,
        )
        .unwrap();
        assert!(
            preview
                .changes
                .iter()
                .any(|c| c.field == "network.mixed_port")
        );
        assert!(preview.changes.iter().any(|c| c.field == "test_sites"));
        assert!(
            preview
                .changes
                .iter()
                .any(|c| c.field == "ip_providers.active")
        );
        assert!(
            preview
                .changes
                .iter()
                .any(|c| c.field == "automation.observe_enabled")
        );
    }

    #[test]
    fn silent_login_remains_a_local_preference() {
        let local = ApplicationSettings {
            launch_at_login: true,
            launch_in_tray: true,
            ..Default::default()
        };
        let network = CoreNetworkSettings::default();
        let providers = IpProviderSettings::default();
        let automation = PortableAutomation::default();
        let bytes =
            export_portable_settings(&local, &network, &[], &providers, &automation).unwrap();
        assert!(
            !parse_portable_settings(&bytes)
                .unwrap()
                .settings
                .launch_in_tray
        );
        let preview =
            portable_settings_preview(&local, &network, &[], &providers, &automation, &bytes)
                .unwrap();
        assert!(!preview.changes.iter().any(|c| c.field == "launch_in_tray"));
    }

    #[test]
    fn rejects_v1_v2_and_incomplete_or_unknown_fields() {
        let bytes = export_portable_settings(
            &ApplicationSettings::default(),
            &CoreNetworkSettings::default(),
            &[],
            &IpProviderSettings::default(),
            &PortableAutomation::default(),
        )
        .unwrap();

        for unsupported_version in [1_u32, 2_u32, 4_u32] {
            let mut mutated: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            mutated["version"] = unsupported_version.into();
            assert_eq!(
                parse_portable_settings(&serde_json::to_vec(&mutated).unwrap())
                    .unwrap_err()
                    .code,
                ErrorCode::ValidationFailed,
                "version {unsupported_version} must be rejected"
            );
        }

        // Legacy v2 shape (missing test_sites, ip_providers, automation) is rejected.
        assert_eq!(
            parse_portable_settings(br#"{"version":2,"settings":{},"network":{}}"#)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert_eq!(
            parse_portable_settings(br#"{"version":3,"settings":{}}"#)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );

        let mut extra: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        extra["secret"] = "nope".into();
        assert_eq!(
            parse_portable_settings(&serde_json::to_vec(&extra).unwrap())
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }

    #[test]
    fn sanitizes_folded_escaped_dns_scalars_path_tokens_and_custom_endpoint_urls() {
        let settings = ApplicationSettings::default();
        let network = CoreNetworkSettings {
            dns_override: true,
            dns_yaml: "enable: true\nnameserver:\n  - \"https://alice:s3cr3t\\x40doh.example.com/dns-query?token=escaped#PROXY\"\n  - >-\n    https://dns.nextdns.io/a1b2c3f4\n  - https://doh.example.org/token/my-private-secret/dns-query\n  - https://1.1.1.1/dns-query\n".into(),
            ..Default::default()
        };
        let test_sites = vec![NetworkTestSite {
            id: "custom-secret".into(),
            name: "Private Probe".into(),
            url: "https://probe-user:probe-pass@probe.example.com/check?api_key=leak123#token=frag"
                .into(),
            custom: true,
        }];
        let ip_providers = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: crate::domain::CustomIpProviderConfig {
                name: "Corp IP".into(),
                ipv4_url: "https://u:p@ip4.example.com/json?key=secretv4".into(),
                ipv6_url: "https://u2:p2@ip6.example.com/json?token=secretv6".into(),
                ..Default::default()
            },
        };
        let automation = PortableAutomation::default();

        let bytes =
            export_portable_settings(&settings, &network, &test_sites, &ip_providers, &automation)
                .unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();

        for secret in [
            "alice",
            "s3cr3t",
            "token=escaped",
            "a1b2c3f4",
            "my-private-secret",
            "probe-user",
            "probe-pass",
            "api_key=leak123",
            "token=frag",
            "secretv4",
            "secretv6",
        ] {
            assert!(!text.contains(secret), "export leaked '{secret}':\n{text}");
        }
        assert!(text.contains("https://doh.example.com/dns-query#PROXY"));
        assert!(text.contains("https://dns.nextdns.io/"));
        assert!(text.contains("https://doh.example.org/dns-query"));
        assert!(text.contains("https://1.1.1.1/dns-query"));

        let bundle = parse_portable_settings(&bytes).unwrap();
        assert_eq!(bundle.test_sites[0].url, "https://probe.example.com/check");
        assert_eq!(
            bundle.ip_providers.custom.ipv4_url,
            "https://ip4.example.com/json"
        );
        assert_eq!(
            bundle.ip_providers.custom.ipv6_url,
            "https://ip6.example.com/json"
        );
    }
}
