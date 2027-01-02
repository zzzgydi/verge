use super::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TunStack {
    #[default]
    Mixed,
    System,
    Gvisor,
}

impl TunStack {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::System => "system",
            Self::Gvisor => "gvisor",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "mixed" => Some(Self::Mixed),
            "system" => Some(Self::System),
            "gvisor" => Some(Self::Gvisor),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunConfigSettings {
    pub stack: TunStack,
    pub mtu: u16,
    pub strict_route: bool,
    pub auto_detect_interface: bool,
    pub dns_hijack: Vec<String>,
    pub endpoint_independent_nat: bool,
    pub gso: bool,
    pub udp_timeout: u32,
}

impl Default for TunConfigSettings {
    fn default() -> Self {
        Self {
            stack: TunStack::default(),
            mtu: 9000,
            strict_route: false,
            auto_detect_interface: true,
            dns_hijack: vec!["any:53".to_string()],
            endpoint_independent_nat: false,
            gso: false,
            udp_timeout: 300,
        }
    }
}

impl TunConfigSettings {
    pub const fn stack_name(&self) -> &'static str {
        self.stack.as_str()
    }

    pub fn set_stack_name(&mut self, name: &str) -> bool {
        let Some(stack) = TunStack::from_name(name) else {
            return false;
        };
        self.stack = stack;
        true
    }

    pub fn validate(&self) -> Result<(), AppError> {
        let invalid = |message| AppError::new(ErrorCode::ValidationFailed, message);
        if self.mtu < 1280 {
            return Err(invalid("TUN MTU 必须在 1280–65535 之间"));
        }
        if !(10..=3600).contains(&self.udp_timeout) {
            return Err(invalid("UDP 会话超时必须在 10–3600 秒之间"));
        }
        for entry in &self.dns_hijack {
            let trimmed = entry.trim();
            if trimmed.is_empty()
                || trimmed != entry.as_str()
                || entry.chars().any(char::is_control)
            {
                return Err(invalid(
                    "DNS 劫持条目不能为空，且不能包含前后空白、换行或控制字符",
                ));
            }
        }
        Ok(())
    }
}

/// Placement of the UDP/443 guard in Mihomo's rule list. The rule is
/// retained across live mode switches but only evaluated in rule mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuicPolicy {
    #[default]
    Off,
    Smart,
    Always,
}

/// User overrides are separate from subscription YAML and temporary TUN state.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoreNetworkSettings {
    pub tailscale: Box<super::TailscaleSettings>,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub unified_delay: bool,
    pub quic_policy: QuicPolicy,
    pub log_level: String,
    pub mixed_port: u16,
    pub dns_override: bool,
    pub dns_yaml: String,
    pub external_controller: ExternalControllerSettings,
    #[serde(default)]
    pub tun: TunConfigSettings,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalControllerSettings {
    pub enabled: bool,
    pub address: String,
    pub secret: String,
}
impl std::fmt::Debug for ExternalControllerSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalControllerSettings")
            .field("enabled", &self.enabled)
            .field("address", &self.address)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}
impl Default for ExternalControllerSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            address: "127.0.0.1:9097".into(),
            secret: String::new(),
        }
    }
}
impl Default for CoreNetworkSettings {
    fn default() -> Self {
        Self {
            tailscale: Default::default(), allow_lan: false, ipv6: false, unified_delay: true,
            quic_policy: QuicPolicy::Off, log_level: "info".into(), mixed_port: 7897, dns_override: false,
            dns_yaml: "enable: true\nenhanced-mode: fake-ip\nfake-ip-range: 198.18.0.1/16\nnameserver:\n  - https://1.1.1.1/dns-query\n  - https://dns.alidns.com/dns-query\n".into(),
            external_controller: ExternalControllerSettings::default(),
            tun: TunConfigSettings::default(),
        }
    }
}
impl CoreNetworkSettings {
    pub fn validate(&self) -> Result<(), AppError> {
        self.tailscale.validate()?;
        self.tun.validate()?;
        let invalid = |message| AppError::new(ErrorCode::ValidationFailed, message);
        if self.mixed_port == 0 {
            return Err(invalid("代理端口必须在 1–65535 之间"));
        }
        if !["silent", "error", "warning", "info", "debug"].contains(&self.log_level.as_str()) {
            return Err(invalid("日志等级无效"));
        }
        if self.dns_yaml.len() > 64 * 1024 {
            return Err(invalid("DNS 配置不能超过 64 KiB"));
        }
        let dns: serde_yaml::Value = serde_yaml::from_str(&self.dns_yaml)
            .map_err(|_| invalid("DNS 配置必须是有效的 YAML 映射"))?;
        if !dns.is_mapping() || dns.get("dns").is_some() {
            return Err(invalid("请填写 dns 下的配置字段，不要包含外层 dns 键"));
        }
        let controller = &self.external_controller;
        let address = controller
            .address
            .parse::<std::net::SocketAddr>()
            .map_err(|_| invalid("控制器地址必须是 IP:端口，例如 127.0.0.1:9097"))?;
        if address.port() == 0 || (controller.enabled && address.port() == self.mixed_port) {
            return Err(invalid("控制器端口必须有效，且不能与代理端口相同"));
        }
        if controller.secret.len() > 1024
            || controller
                .secret
                .chars()
                .any(|c| c.is_control() || !c.is_ascii())
        {
            return Err(invalid(
                "API 密钥只能包含可打印的 ASCII 字符，最多 1024 字节",
            ));
        }
        if controller.enabled && controller.secret.trim().is_empty() {
            return Err(invalid("启用外部控制器前请设置 API 密钥"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunFailureReason {
    HelperDisconnected,
    ManagedCoreExited,
    StateVerificationFailed,
    RouteConflict,
    RecoveryInterrupted,
    #[default]
    #[serde(other)]
    Unknown,
}

impl TunFailureReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HelperDisconnected => "helper_disconnected",
            Self::ManagedCoreExited => "managed_core_exited",
            Self::StateVerificationFailed => "state_verification_failed",
            Self::RouteConflict => "route_conflict",
            Self::RecoveryInterrupted => "recovery_interrupted",
            Self::Unknown => "unknown",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::HelperDisconnected => "tun.alert.reason.helper_disconnected",
            Self::ManagedCoreExited => "tun.alert.reason.managed_core_exited",
            Self::StateVerificationFailed => "tun.alert.reason.state_verification_failed",
            Self::RouteConflict => "tun.alert.reason.route_conflict",
            Self::RecoveryInterrupted => "tun.alert.reason.recovery_interrupted",
            Self::Unknown => "tun.alert.reason.unknown",
        }
    }

    pub const fn suggestion_key(self) -> &'static str {
        match self {
            Self::HelperDisconnected => "tun.alert.suggestion.helper_disconnected",
            Self::ManagedCoreExited => "tun.alert.suggestion.managed_core_exited",
            Self::StateVerificationFailed => "tun.alert.suggestion.state_verification_failed",
            Self::RouteConflict => "tun.alert.suggestion.route_conflict",
            Self::RecoveryInterrupted => "tun.alert.suggestion.recovery_interrupted",
            Self::Unknown => "tun.alert.suggestion.unknown",
        }
    }
}

/// Redacted failure alert for a failed or interrupted TUN recovery.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TunFailureAlert {
    pub id: u64,
    pub reason: TunFailureReason,
    pub initial_detail: String,
    pub last_error: String,
    pub attempts: u32,
    #[serde(default)]
    pub backoff_seconds: Vec<u64>,
    pub occurred_at: i64,
    pub diagnostics: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_network_overrides() {
        let baseline = CoreNetworkSettings::default();
        assert!(baseline.validate().is_ok());
        let invalid = [
            CoreNetworkSettings {
                mixed_port: 0,
                ..baseline.clone()
            },
            CoreNetworkSettings {
                log_level: "trace".into(),
                ..baseline.clone()
            },
            CoreNetworkSettings {
                dns_yaml: "[broken".into(),
                ..baseline.clone()
            },
            CoreNetworkSettings {
                dns_yaml: "dns: {}".into(),
                ..baseline.clone()
            },
            CoreNetworkSettings {
                external_controller: ExternalControllerSettings {
                    enabled: true,
                    ..Default::default()
                },
                ..baseline.clone()
            },
            CoreNetworkSettings {
                external_controller: ExternalControllerSettings {
                    address: "127.0.0.1:0".into(),
                    ..Default::default()
                },
                ..baseline
            },
        ];
        for settings in invalid {
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn tun_config_defaults_and_backwards_compatible_serde() {
        let defaults = TunConfigSettings::default();
        assert_eq!(defaults.stack, TunStack::Mixed);
        assert_eq!(defaults.stack.as_str(), "mixed");
        assert_eq!(TunStack::System.as_str(), "system");
        assert_eq!(TunStack::Gvisor.as_str(), "gvisor");
        assert_eq!(defaults.mtu, 9000);
        assert!(!defaults.strict_route);
        assert!(defaults.auto_detect_interface);
        assert_eq!(defaults.dns_hijack, vec!["any:53".to_string()]);
        assert!(!defaults.endpoint_independent_nat);
        assert!(!defaults.gso);
        assert_eq!(defaults.udp_timeout, 300);
        assert!(defaults.validate().is_ok());

        let legacy_json = r#"{"allow_lan":true,"mixed_port":7897}"#;
        let decoded: CoreNetworkSettings = serde_json::from_str(legacy_json).unwrap();
        assert!(decoded.allow_lan);
        assert_eq!(decoded.tun, TunConfigSettings::default());

        let stack_json = serde_json::to_string(&TunStack::Gvisor).unwrap();
        assert_eq!(stack_json, r#""gvisor""#);
        let parsed_stack: TunStack = serde_json::from_str(&stack_json).unwrap();
        assert_eq!(parsed_stack, TunStack::Gvisor);
    }

    #[test]
    fn tun_config_validates_bounds_and_dns_hijack_entries() {
        let baseline = CoreNetworkSettings::default();
        let valid_cases = [
            TunConfigSettings {
                mtu: 1280,
                udp_timeout: 10,
                dns_hijack: vec![],
                ..Default::default()
            },
            TunConfigSettings {
                stack: TunStack::System,
                mtu: 65535,
                strict_route: true,
                auto_detect_interface: false,
                dns_hijack: vec!["any:53".into(), "tcp://any:53".into()],
                endpoint_independent_nat: true,
                gso: true,
                udp_timeout: 3600,
            },
        ];
        for tun in valid_cases {
            let settings = CoreNetworkSettings {
                tun,
                ..baseline.clone()
            };
            assert!(settings.validate().is_ok());
        }

        let invalid_cases = [
            TunConfigSettings {
                mtu: 0,
                ..Default::default()
            },
            TunConfigSettings {
                mtu: 1279,
                ..Default::default()
            },
            TunConfigSettings {
                udp_timeout: 9,
                ..Default::default()
            },
            TunConfigSettings {
                udp_timeout: 3601,
                ..Default::default()
            },
            TunConfigSettings {
                dns_hijack: vec![String::new()],
                ..Default::default()
            },
            TunConfigSettings {
                dns_hijack: vec!["   ".into()],
                ..Default::default()
            },
            TunConfigSettings {
                dns_hijack: vec![" any:53".into()],
                ..Default::default()
            },
            TunConfigSettings {
                dns_hijack: vec!["any:53\ntcp://any:53".into()],
                ..Default::default()
            },
            TunConfigSettings {
                dns_hijack: vec!["any:53\u{0007}".into()],
                ..Default::default()
            },
        ];
        for tun in invalid_cases {
            let settings = CoreNetworkSettings {
                tun,
                ..baseline.clone()
            };
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn tun_failure_reason_route_conflict_round_trips_and_preserves_unknown_fallback() {
        let json = serde_json::to_string(&TunFailureReason::RouteConflict).unwrap();
        assert_eq!(json, r#""route_conflict""#);
        assert_eq!(
            serde_json::from_str::<TunFailureReason>(&json).unwrap(),
            TunFailureReason::RouteConflict
        );
        assert_eq!(TunFailureReason::RouteConflict.as_str(), "route_conflict");
        assert_eq!(
            TunFailureReason::RouteConflict.label_key(),
            "tun.alert.reason.route_conflict"
        );
        assert_eq!(
            TunFailureReason::RouteConflict.suggestion_key(),
            "tun.alert.suggestion.route_conflict"
        );
        assert_eq!(
            serde_json::from_str::<TunFailureReason>(r#""future_reason""#).unwrap(),
            TunFailureReason::Unknown
        );
    }
}
