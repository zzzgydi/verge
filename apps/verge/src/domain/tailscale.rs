use super::{AppError, ErrorCode, ProxyDetails, ProxySnapshot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::Ipv4Addr;

pub const TAILSCALE_PROXY: &str = "Verge-Tailscale";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TailscaleOutboundMode {
    NotTailscale,
    TailnetOnly,
    ExitNode,
}

pub fn is_tailscale_proxy_kind(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("tailscale")
}

pub fn tailscale_outbound_mode(
    name: &str,
    details: &ProxyDetails,
    tailscale: Option<&TailscaleSettings>,
) -> TailscaleOutboundMode {
    if !is_tailscale_proxy_kind(&details.kind) {
        return TailscaleOutboundMode::NotTailscale;
    }
    if name == TAILSCALE_PROXY
        && let Some(settings) = tailscale
        && settings.enabled
    {
        return if settings.exit_node.is_some() {
            TailscaleOutboundMode::ExitNode
        } else {
            TailscaleOutboundMode::TailnetOnly
        };
    }
    if let Some(has_exit_node) = details.tailscale_exit_node {
        return if has_exit_node {
            TailscaleOutboundMode::ExitNode
        } else {
            TailscaleOutboundMode::TailnetOnly
        };
    }
    TailscaleOutboundMode::TailnetOnly
}

pub fn apply_tailscale_exit_nodes(
    snapshot: &mut ProxySnapshot,
    exit_nodes: &HashMap<String, bool>,
) {
    for (name, details) in &mut snapshot.proxies {
        if is_tailscale_proxy_kind(&details.kind) {
            details.tailscale_exit_node = exit_nodes.get(name).copied();
        }
    }
}

/// Local overrides only. The tsnet identity belongs to Mihomo's private state directory.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TailscaleSettings {
    pub enabled: bool,
    pub hostname: String,
    pub route_ips: bool,
    pub magic_dns: bool,
    pub subnets: Vec<ipnet::IpNet>,
    pub exit_node: Option<Ipv4Addr>,
}

impl Default for TailscaleSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            hostname: "verge".into(),
            route_ips: true,
            magic_dns: true,
            subnets: Vec::new(),
            exit_node: None,
        }
    }
}

pub(crate) fn is_tailnet_ip(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [100, 64..=127, _, _]) && ip != Ipv4Addr::new(100, 100, 100, 100)
}

fn valid_label(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl TailscaleSettings {
    pub fn from_inputs(device: &str, subnets: &str, exit: &str) -> Result<Self, &'static str> {
        let mut settings = Self {
            enabled: true,
            ..Default::default()
        };
        if !device.trim().is_empty() {
            settings.hostname = device.trim().to_ascii_lowercase();
        }
        if !exit.trim().is_empty() {
            settings.exit_node = Some(exit.trim().parse().map_err(|_| "ts.invalid_ip")?);
        }
        settings.subnets = subnets
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| "ts.invalid_subnets"))
            .collect::<Result<_, _>>()?;
        settings.check()?;
        Ok(settings)
    }

    fn check(&self) -> Result<(), &'static str> {
        if !valid_label(&self.hostname) {
            return Err("ts.invalid_name");
        }
        if self.exit_node.is_some_and(|ip| !is_tailnet_ip(ip)) {
            return Err("ts.invalid_ip");
        }
        if self
            .subnets
            .iter()
            .any(|net| net.prefix_len() == 0 || net.addr() != net.network())
        {
            return Err("ts.invalid_subnets");
        }
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<(), AppError> {
        self.check()
            .map_err(|key| AppError::new(ErrorCode::ValidationFailed, key))
    }
}

/// Saved TailRemote desktop bookmark. Only used by the GUI shortcut; never touches Mihomo config.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TailRemoteTarget {
    pub id: String,
    pub name: String,
    pub address: String,
}

pub(crate) fn tailremote_display(address: &str) -> &str {
    address
        .trim()
        .strip_prefix("https://")
        .unwrap_or(address.trim())
        .trim_end_matches('/')
}

pub fn validate_tailremote_targets(targets: &[TailRemoteTarget]) -> Result<(), AppError> {
    if targets.len() > 64 {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "at most 64 TailRemote targets are supported",
        ));
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    for target in targets {
        let id = target.id.trim();
        if id.is_empty() || id.len() > 64 || !seen_ids.insert(id) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "TailRemote target id must be non-empty and unique",
            ));
        }
        let name = target.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "TailRemote target name must be 1 to 80 characters",
            ));
        }
        tailremote_url(&target.address)
            .map_err(|key| AppError::new(ErrorCode::ValidationFailed, key))?;
    }
    Ok(())
}

/// Only the optional desktop shortcut uses the TailRemote port.
pub(crate) fn tailremote_url(input: &str) -> Result<String, &'static str> {
    let target = input.trim().trim_end_matches('/');
    let authority = target.strip_prefix("https://").unwrap_or(target);
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| "ts.invalid_target")?),
        None => (authority, 7443),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if port == 0
        || host.len() > 253
        || !host.ends_with(".ts.net")
        || host.split('.').count() < 4
        || !host.split('.').all(valid_label)
    {
        return Err("ts.invalid_target");
    }
    Ok(format!("https://{host}:{port}/"))
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct LoginUrl(String);

impl TryFrom<String> for LoginUrl {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value).ok_or("invalid Tailscale sign-in link")
    }
}

impl std::fmt::Debug for LoginUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginUrl([REDACTED])")
    }
}

impl LoginUrl {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let code = text.strip_prefix("https://login.tailscale.com/a/")?;
        (!code.is_empty()
            && code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
        .then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum TailscaleStatus {
    #[default]
    Unchecked,
    SignIn(LoginUrl),
    AwaitingApproval,
    Authorized {
        ipv4: Option<Ipv4Addr>,
    },
    Unconfirmed,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tailscale_needs_no_destination_and_validates_optional_routes() {
        let ts = TailscaleSettings::from_inputs("", "", "").unwrap();
        assert!(ts.enabled && ts.route_ips && ts.magic_dns);
        assert!(ts.subnets.is_empty() && ts.exit_node.is_none());
        let ts = TailscaleSettings::from_inputs("office", "10.10.0.0/16, fd00::/64", "100.64.1.1")
            .unwrap();
        assert_eq!(ts.subnets.len(), 2);
        for bad in ["10.0.1.1/16", "0.0.0.0/0", "::/0", "10.0.1.0/24,DIRECT"] {
            assert!(TailscaleSettings::from_inputs("", bad, "").is_err());
        }
        for bad in ["127.0.0.1", "100.128.1.1", "100.100.100.100"] {
            assert!(TailscaleSettings::from_inputs("", "", bad).is_err());
        }
        assert!(TailscaleSettings::from_inputs("not ok", "", "").is_err());
    }

    #[test]
    fn tailremote_accepts_only_https_device_names() {
        assert_eq!(
            tailremote_url(" Mac.Home.ts.net ").unwrap(),
            "https://mac.home.ts.net:7443/"
        );
        assert_eq!(
            tailremote_url("https://mac.home.ts.net:8443/").unwrap(),
            "https://mac.home.ts.net:8443/"
        );
        for bad in [
            "",
            "mac.ts.net",
            "example.org",
            "http://mac.home.ts.net",
            "user@mac.home.ts.net",
            "mac.home.ts.net:0",
            "mac.home.ts.net/a",
            "127.0.0.1",
        ] {
            assert!(tailremote_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tailremote_targets_validate_names_ids_and_addresses() {
        let valid = vec![
            TailRemoteTarget {
                id: "home-mac".into(),
                name: "家里 Mac".into(),
                address: tailremote_url("mac.home.ts.net").unwrap(),
            },
            TailRemoteTarget {
                id: "office-pc".into(),
                name: "公司电脑".into(),
                address: tailremote_url("https://pc.office.ts.net:8443/").unwrap(),
            },
        ];
        validate_tailremote_targets(&valid).unwrap();
        assert_eq!(
            tailremote_display(&valid[0].address),
            "mac.home.ts.net:7443"
        );
        assert_eq!(
            tailremote_display(&valid[1].address),
            "pc.office.ts.net:8443"
        );

        // Duplicate id
        let dup = vec![
            valid[0].clone(),
            TailRemoteTarget {
                id: "home-mac".into(),
                name: "另一个".into(),
                address: "https://other.home.ts.net:7443/".into(),
            },
        ];
        assert!(validate_tailremote_targets(&dup).is_err());

        // Empty name
        assert!(
            validate_tailremote_targets(&[TailRemoteTarget {
                id: "a".into(),
                name: "   ".into(),
                address: "https://mac.home.ts.net:7443/".into(),
            }])
            .is_err()
        );

        // Invalid address
        assert!(
            validate_tailremote_targets(&[TailRemoteTarget {
                id: "a".into(),
                name: "Mac".into(),
                address: "http://127.0.0.1:7443".into(),
            }])
            .is_err()
        );
    }

    #[test]
    fn tailscale_outbound_mode_distinguishes_exit_node_and_tailnet_only() {
        let normal = ProxyDetails {
            kind: "Shadowsocks".into(),
            ..Default::default()
        };
        assert_eq!(
            tailscale_outbound_mode("HK-01", &normal, None),
            TailscaleOutboundMode::NotTailscale
        );

        let ts_plain = ProxyDetails {
            kind: "Tailscale".into(),
            ..Default::default()
        };
        let ts_enabled_no_exit = TailscaleSettings::from_inputs("verge", "", "").unwrap();
        let ts_enabled_with_exit =
            TailscaleSettings::from_inputs("verge", "", "100.64.1.1").unwrap();
        let ts_disabled = TailscaleSettings::default();

        assert_eq!(
            tailscale_outbound_mode(TAILSCALE_PROXY, &ts_plain, Some(&ts_enabled_no_exit)),
            TailscaleOutboundMode::TailnetOnly
        );
        assert_eq!(
            tailscale_outbound_mode(TAILSCALE_PROXY, &ts_plain, Some(&ts_enabled_with_exit)),
            TailscaleOutboundMode::ExitNode
        );

        let ts_with_meta = ProxyDetails {
            kind: "tailscale".into(),
            tailscale_exit_node: Some(true),
            ..Default::default()
        };
        assert_eq!(
            tailscale_outbound_mode(TAILSCALE_PROXY, &ts_with_meta, Some(&ts_enabled_no_exit)),
            TailscaleOutboundMode::TailnetOnly
        );
        assert_eq!(
            tailscale_outbound_mode(TAILSCALE_PROXY, &ts_with_meta, Some(&ts_disabled)),
            TailscaleOutboundMode::ExitNode
        );
        assert_eq!(
            tailscale_outbound_mode("Custom-TS", &ts_with_meta, Some(&ts_enabled_no_exit)),
            TailscaleOutboundMode::ExitNode
        );

        let ts_without_meta_exit = ProxyDetails {
            kind: "TAILSCALE".into(),
            tailscale_exit_node: Some(false),
            ..Default::default()
        };
        assert_eq!(
            tailscale_outbound_mode(
                "Custom-TS",
                &ts_without_meta_exit,
                Some(&ts_enabled_with_exit)
            ),
            TailscaleOutboundMode::TailnetOnly
        );
        assert_eq!(
            tailscale_outbound_mode("Unknown-TS", &ts_plain, Some(&ts_enabled_with_exit)),
            TailscaleOutboundMode::TailnetOnly
        );
    }
}
