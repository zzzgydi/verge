#[cfg(unix)]
pub mod descriptor;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 3;
pub const MAX_REQUEST_BYTES: u64 = 16 * 1024;
/// Total wait for the Helper backend and macOS network preferences locks.
pub const SYSTEM_PROXY_LOCK_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);
pub const WINDOWS_HELPER_PIPE_NAME: &str = r"\\.\pipe\verge-helper-v2";
pub const WINDOWS_HELPER_SERVICE_NAME: &str = "VergeHelper";

/// Errors returned when validating a newline-delimited IPC request frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameBoundaryError {
    MissingNewline,
    TooLarge,
    EmbeddedNewline,
    InvalidUtf8,
}

impl std::fmt::Display for FrameBoundaryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingNewline => formatter.write_str("request frame must end with a newline"),
            Self::TooLarge => formatter.write_str("request frame exceeds maximum allowed size"),
            Self::EmbeddedNewline => {
                formatter.write_str("request frame contains an unexpected newline")
            }
            Self::InvalidUtf8 => formatter.write_str("request frame is not valid UTF-8"),
        }
    }
}

impl std::error::Error for FrameBoundaryError {}

/// Validate strict newline-delimited framing within `MAX_REQUEST_BYTES` and
/// return the UTF-8 payload without its terminating `\n`.
pub fn validate_frame_payload(bytes: &[u8]) -> Result<&str, FrameBoundaryError> {
    if bytes.len() as u64 > MAX_REQUEST_BYTES {
        return Err(FrameBoundaryError::TooLarge);
    }
    let Some(payload) = bytes.strip_suffix(b"\n") else {
        return Err(FrameBoundaryError::MissingNewline);
    };
    if payload.contains(&b'\n') {
        return Err(FrameBoundaryError::EmbeddedNewline);
    }
    std::str::from_utf8(payload).map_err(|_| FrameBoundaryError::InvalidUtf8)
}

/// 单个协议（HTTP / HTTPS / SOCKS）的系统代理期望状态。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SystemProxyProtocolPatch {
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
}

/// 单个网络服务的完整系统代理期望状态，供 helper 在单次 SCPreferences 事务中原子写入。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SystemProxyServicePatch {
    pub service: String,
    pub web: SystemProxyProtocolPatch,
    pub secure_web: SystemProxyProtocolPatch,
    pub socks: SystemProxyProtocolPatch,
    pub auto_proxy_enabled: bool,
    #[serde(default)]
    pub auto_proxy_url: Option<String>,
    #[serde(default)]
    pub bypass: Vec<String>,
}

/// TUN 生命周期请求参数。helper 侧负责逐字段校验；这里只做传输。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TunConfig {
    /// 期望的设备名（`utunN`）；None 表示由 helper 分配空闲单元。
    #[serde(default)]
    pub device: Option<String>,
    /// 设备 IPv4 地址（点分十进制）。
    pub address: String,
    /// IPv4 网络掩码（点分十进制）。
    pub netmask: String,
    pub mtu: u16,
    /// 需要挂到设备上的路由表项（CIDR，如 `198.18.0.0/16`）。
    #[serde(default)]
    pub routes: Vec<String>,
}

impl TunConfig {
    /// Verge 默认的 TUN 参数：与 Mihomo 默认 TUN 地址段保持一致。
    pub fn verge_default() -> Self {
        Self {
            device: None,
            address: "198.18.0.1".into(),
            netmask: "255.255.0.0".into(),
            mtu: 9_000,
            routes: vec!["198.18.0.0/16".into()],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperRequest {
    Ping {
        protocol_version: u32,
    },
    GetCapabilities,
    /// A connection-owned device; the descriptor is sent through SCM_RIGHTS.
    LeaseTun {
        ipv6: bool,
    },
    /// device 为 None 时拆除 helper 当前管理的全部 TUN 设备。
    DisableTun {
        device: Option<String>,
    },
    /// 在单次 SCPreferences 事务中原子写入多个网络服务的系统代理配置。
    ApplySystemProxy {
        services: Vec<SystemProxyServicePatch>,
    },
    /// Start an elevated Mihomo core with Wintun TUN on Windows, bound to this pipe lease.
    StartCore {
        binary: String,
        working_dir: String,
        config_path: String,
    },
    /// Stop the helper-managed elevated Mihomo core on Windows.
    StopCore,
}

/// Parse a numeric `major.minor[.patch]` helper version string (optional leading `v`/`V`).
pub fn parse_helper_version(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    let mut parts = trimmed.split('.');
    let major = parse_version_part(parts.next()?)?;
    let minor = parse_version_part(parts.next()?)?;
    let patch = match parts.next() {
        Some(part) => parse_version_part(part)?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_version_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Returns `true` when the installed helper program version is missing/empty or
/// older than the bundled helper version. Newer installed versions return `false`.
pub fn helper_version_is_older(installed: Option<&str>, bundled: &str) -> bool {
    fn parse(raw: &str) -> Option<semver::Version> {
        let raw = raw.trim();
        let version = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
        semver::Version::parse(version).ok().or_else(|| {
            // Legacy helpers also reported major.minor.
            let (major, minor, patch) = parse_helper_version(raw)?;
            Some(semver::Version::new(major, minor, patch))
        })
    }

    let Some(bundled) = parse(bundled) else {
        return false;
    };
    let Some(installed) = installed.map(str::trim).filter(|value| !value.is_empty()) else {
        return true;
    };
    parse(installed).is_some_and(|version| version.cmp_precedence(&bundled).is_lt())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HelperResponse {
    Pong {
        protocol_version: u32,
    },
    Capabilities {
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper_version: Option<String>,
        tun_lifecycle: bool,
        #[serde(default)]
        tun_fd_lease: bool,
        #[serde(default)]
        system_proxy: bool,
        #[serde(default)]
        managed_core_tun: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        managed_core_sha256: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        managed_data_dir: Option<String>,
    },
    /// TUN 已就绪，返回实际设备名（如 `utun4`）。
    TunEnabled {
        device: String,
    },
    TunDisabled,
    SystemProxyApplied,
    CoreStarted {
        pid: u32,
    },
    CoreStopped,
    Error {
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tun_requests_and_responses_round_trip() {
        let requests = [
            HelperRequest::LeaseTun { ipv6: false },
            HelperRequest::LeaseTun { ipv6: true },
            HelperRequest::DisableTun {
                device: Some("utun7".into()),
            },
            HelperRequest::DisableTun { device: None },
            HelperRequest::ApplySystemProxy {
                services: vec![SystemProxyServicePatch {
                    service: "Wi-Fi".into(),
                    web: SystemProxyProtocolPatch {
                        enabled: true,
                        host: "127.0.0.1".into(),
                        port: 7897,
                    },
                    secure_web: SystemProxyProtocolPatch {
                        enabled: true,
                        host: "127.0.0.1".into(),
                        port: 7897,
                    },
                    socks: SystemProxyProtocolPatch {
                        enabled: false,
                        host: String::new(),
                        port: 0,
                    },
                    auto_proxy_enabled: false,
                    auto_proxy_url: None,
                    bypass: vec!["localhost".into(), "127.0.0.1".into()],
                }],
            },
        ];
        for request in requests {
            let bytes = serde_json::to_vec(&request).unwrap();
            assert_eq!(
                serde_json::from_slice::<HelperRequest>(&bytes).unwrap(),
                request
            );
        }
        let responses = [
            HelperResponse::TunEnabled {
                device: "utun4".into(),
            },
            HelperResponse::TunDisabled,
            HelperResponse::SystemProxyApplied,
            HelperResponse::Error {
                code: "invalid_tun_config".into(),
                message: "bad device".into(),
            },
        ];
        for response in responses {
            let bytes = serde_json::to_vec(&response).unwrap();
            assert_eq!(
                serde_json::from_slice::<HelperResponse>(&bytes).unwrap(),
                response
            );
        }
    }

    #[test]
    fn verge_default_matches_mihomo_tun_defaults() {
        let config = TunConfig::verge_default();
        assert_eq!(config.device, None);
        assert_eq!(config.address, "198.18.0.1");
        assert_eq!(config.netmask, "255.255.0.0");
        assert!(config.mtu > 0);
        assert_eq!(config.routes, ["198.18.0.0/16"]);
    }

    #[test]
    fn managed_core_requests_and_legacy_capabilities_round_trip() {
        let legacy = br#"{"type":"capabilities","protocol_version":2,"tun_lifecycle":true,"tun_fd_lease":true,"system_proxy":true}"#;
        let parsed: HelperResponse = serde_json::from_slice(legacy).unwrap();
        assert_eq!(
            parsed,
            HelperResponse::Capabilities {
                protocol_version: 2,
                helper_version: None,
                tun_lifecycle: true,
                tun_fd_lease: true,
                system_proxy: true,
                managed_core_tun: false,
                managed_core_sha256: None,
                managed_data_dir: None,
            }
        );
        let legacy_v3 = br#"{"type":"capabilities","protocol_version":3,"tun_lifecycle":true,"tun_fd_lease":true,"system_proxy":true}"#;
        assert_eq!(
            serde_json::from_slice::<HelperResponse>(legacy_v3).unwrap(),
            HelperResponse::Capabilities {
                protocol_version: 3,
                helper_version: None,
                tun_lifecycle: true,
                tun_fd_lease: true,
                system_proxy: true,
                managed_core_tun: false,
                managed_core_sha256: None,
                managed_data_dir: None,
            }
        );
        let windows_caps = HelperResponse::Capabilities {
            protocol_version: PROTOCOL_VERSION,
            helper_version: Some("0.1.0".into()),
            tun_lifecycle: false,
            tun_fd_lease: false,
            system_proxy: false,
            managed_core_tun: true,
            managed_core_sha256: Some("a".repeat(64)),
            managed_data_dir: Some(r"C:\Users\demo\Library\Application Support\Verge".into()),
        };
        let encoded_caps = serde_json::to_vec(&windows_caps).unwrap();
        assert_eq!(
            serde_json::from_slice::<HelperResponse>(&encoded_caps).unwrap(),
            windows_caps
        );
        let req = HelperRequest::StartCore {
            binary: r"C:\Program Files\Verge\sidecar\verge-mihomo.exe".into(),
            working_dir: r"C:\Users\demo\Verge\mihomo".into(),
            config_path: r"C:\Users\demo\Verge\profiles\runtime-config.yaml".into(),
        };
        let encoded = serde_json::to_vec(&req).unwrap();
        assert_eq!(serde_json::from_slice::<HelperRequest>(&encoded).unwrap(), req);
        let stop = serde_json::to_vec(&HelperRequest::StopCore).unwrap();
        assert_eq!(
            serde_json::from_slice::<HelperRequest>(&stop).unwrap(),
            HelperRequest::StopCore
        );
        let started = HelperResponse::CoreStarted { pid: 4242 };
        let encoded = serde_json::to_vec(&started).unwrap();
        assert_eq!(
            serde_json::from_slice::<HelperResponse>(&encoded).unwrap(),
            started
        );
        let stopped = serde_json::to_vec(&HelperResponse::CoreStopped).unwrap();
        assert_eq!(
            serde_json::from_slice::<HelperResponse>(&stopped).unwrap(),
            HelperResponse::CoreStopped
        );
    }

    #[test]
    fn protocol_version_is_v3() {
        assert_eq!(PROTOCOL_VERSION, 3);
    }

    #[test]
    fn helper_version_parsing_and_older_comparison() {
        assert_eq!(parse_helper_version("0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_helper_version("v0.2"), Some((0, 2, 0)));
        assert_eq!(parse_helper_version("V1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_helper_version("0.1.0-beta.1"), None);
        assert_eq!(parse_helper_version(""), None);
        assert_eq!(parse_helper_version("1"), None);
        assert_eq!(parse_helper_version("1.2.3.4"), None);

        // Missing or empty installed version is treated as older (legacy v3 helper).
        assert!(helper_version_is_older(None, "0.1.0"));
        assert!(helper_version_is_older(Some("   "), "0.1.0"));

        // Strictly older semver prompts optional upgrade; equal or newer does not.
        assert!(helper_version_is_older(Some("0.0.9"), "0.1.0"));
        assert!(helper_version_is_older(Some("0.1.0"), "0.2.0"));
        assert!(!helper_version_is_older(Some("0.1.0"), "0.1.0"));
        assert!(!helper_version_is_older(Some("v0.1.0"), "0.1.0"));
        assert!(!helper_version_is_older(Some("0.2.0"), "0.1.0"));
        assert!(!helper_version_is_older(Some("0.1.0"), ""));

        // Prereleases sort before stable releases with the same numeric version.
        assert!(helper_version_is_older(Some("0.1.0-dev"), "0.1.0"));
        assert!(!helper_version_is_older(Some("0.1.0-dev"), "0.1.0-dev"));
    }

    #[test]
    fn frame_payload_validation_enforces_newline_and_size_boundaries() {
        let valid = b"{\"type\":\"get_capabilities\"}\n";
        assert_eq!(
            validate_frame_payload(valid).unwrap(),
            "{\"type\":\"get_capabilities\"}"
        );
        assert_eq!(
            validate_frame_payload(b"{\"type\":\"get_capabilities\"}"),
            Err(FrameBoundaryError::MissingNewline)
        );
        assert_eq!(
            validate_frame_payload(
                b"{\"type\":\"get_capabilities\"}\n{\"type\":\"get_capabilities\"}\n"
            ),
            Err(FrameBoundaryError::EmbeddedNewline)
        );
        assert_eq!(
            validate_frame_payload(&[0xff, b'\n']),
            Err(FrameBoundaryError::InvalidUtf8)
        );
        let mut oversized = vec![b' '; usize::try_from(MAX_REQUEST_BYTES).unwrap()];
        oversized.push(b'\n');
        assert_eq!(
            validate_frame_payload(&oversized),
            Err(FrameBoundaryError::TooLarge)
        );
        let exact_limit = vec![b' '; usize::try_from(MAX_REQUEST_BYTES).unwrap() - 1];
        let exact_frame = [exact_limit.as_slice(), b"\n"].concat();
        assert!(validate_frame_payload(&exact_frame).is_ok());
    }
}
