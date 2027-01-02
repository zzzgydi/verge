mod tun;
pub(crate) use tun::TunLease;
#[cfg(any(not(target_os = "macos"), test))]
mod desktop_proxy;
#[cfg(any(target_os = "linux", test))]
pub(crate) use desktop_proxy::proxy_resume_block_path;
mod network_context;
mod pac;
#[cfg(windows)]
mod probe_route;
#[cfg(windows)]
pub(crate) use probe_route::probe_outbound_interface;
mod proxy_watch;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod tun_dns;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use proxy_watch::ProxyWatchController;
pub(crate) use proxy_watch::proxy_watch_main;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use proxy_watch::spawn_termination_watcher;
#[cfg(target_os = "macos")]
mod proxy_snapshot;
#[cfg(target_os = "macos")]
pub use network_context::MacNetworkWatcher;
pub use network_context::{MacNetworkContextProvider, NetworkContextProvider};
#[cfg(any(target_os = "macos", test))]
pub use network_context::{NetworkChangeCoalescer, NetworkChangeReason, NetworkWatchSignal};
#[cfg(unix)]
mod rotating_log;
pub use pac::PacServer;
#[cfg(unix)]
use std::io::{BufRead, BufReader, Read};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::{
    fs,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

use fs2::FileExt;

use crate::domain::{
    AppError, ErrorCode, HelperIncompatibilityReason, HelperStatus, ProxyEndpoint,
    SystemProxyState, SystemProxyTarget,
};
#[cfg(target_os = "macos")]
use crate::domain::{AutoProxyState, ProxyProtocolState, SystemProxyServiceState};
#[cfg(unix)]
use verge_helper_protocol::MAX_REQUEST_BYTES;
#[cfg(target_os = "macos")]
use verge_helper_protocol::SystemProxyProtocolPatch;
use verge_helper_protocol::{
    HelperRequest, HelperResponse, PROTOCOL_VERSION, SystemProxyServicePatch,
};

mod app_bundle;
pub use app_bundle::{bundle_short_version, current_app_bundle, directory_writable};

mod helper_install;
pub use helper_install::{
    BUNDLED_HELPER_VERSION, HELPER_LABEL, HELPER_SOCKET_PATH, HelperBundle, HelperInstallLayout,
    MacHelperInstaller, bundled_resources_directory, current_uid, discover_bundled_helper,
    run_privileged_script, shell_quote,
};

mod tray_types;
pub use tray_types::{TrayCommand, TrayDirectory, TrayIndicator, TrayMenuState, TraySnapshot};
#[cfg(target_os = "macos")]
mod tray;
#[cfg(target_os = "macos")]
pub use tray::{TrayService, TrayUpdateSender};
#[cfg(target_os = "windows")]
mod tray_windows;
#[cfg(any(target_os = "windows", test))]
mod tray_windows_icon;
#[cfg(target_os = "windows")]
pub use tray_windows::{TrayService, TrayUpdateSender};
#[cfg(target_os = "linux")]
mod tray_linux;
#[cfg(target_os = "linux")]
pub use tray_linux::{TrayService, TrayUpdateSender};
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod tray_stub;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub use tray_stub::{TrayService, TrayUpdateSender};

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod hotkey;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use hotkey::{GlobalHotKeyBackend, HotkeyBackend, HotkeyRegistration, spawn_hotkey_listener};

mod desktop_env;
#[cfg(any(target_os = "linux", test))]
pub use desktop_env::is_wayland_session;
pub use desktop_env::{
    detect_desktop_capabilities, detect_linux_capabilities_from_env, detect_linux_desktop_from_env,
    is_wayland_session_from_env,
};

#[cfg(any(target_os = "linux", test))]
mod hotkey_portal;
#[cfg(target_os = "linux")]
pub use hotkey_portal::run_wayland_portal_loop;

mod daemon;
#[cfg(target_os = "macos")]
pub(crate) mod window_drag;
#[cfg(target_os = "macos")]
pub use daemon::finish_gui_window_activation;
pub use daemon::{
    StderrLog, daemon_socket_path, redirect_stderr, redirect_stderr_to_log, restore_gui_windows,
    run_accessory_appkit_loop, spawn_daemon, spawn_daemon_child,
};

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod login_item;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub use login_item::AutoLaunchLoginItem;

/// Compare the actual registration, including its arguments, when saving settings.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LoginMode {
    #[default]
    Disabled,
    Window,
    Tray,
}

impl LoginMode {
    pub(crate) fn from_settings(settings: &crate::domain::ApplicationSettings) -> Self {
        if cfg!(windows) && settings.launch_at_login && settings.launch_in_tray {
            Self::Tray
        } else {
            Self::from_enabled(settings.launch_at_login)
        }
    }

    fn from_enabled(enabled: bool) -> Self {
        if enabled {
            Self::Window
        } else {
            Self::Disabled
        }
    }

    pub(crate) fn enabled(self) -> bool {
        self != Self::Disabled
    }
}

/// 登录启动（launch at login）能力抽象，实现可注入、可 fake 测试。
pub trait LoginItemService {
    /// 当前登录方式（等待系统批准不视为启用）。
    fn status(&mut self) -> Result<LoginMode, AppError>;
    /// 注册或注销登录项。
    fn set_mode(&mut self, mode: LoginMode) -> Result<(), AppError>;
}

/// 当前平台的默认登录启动实现。
pub fn default_login_item_service() -> Box<dyn LoginItemService + Send> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    {
        Box::new(AutoLaunchLoginItem::new())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Box::new(UnsupportedLoginItem)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
struct UnsupportedLoginItem;

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
impl LoginItemService for UnsupportedLoginItem {
    fn status(&mut self) -> Result<LoginMode, AppError> {
        Err(platform_error(
            "launch at login is not supported on this platform",
        ))
    }

    fn set_mode(&mut self, _mode: LoginMode) -> Result<(), AppError> {
        Err(platform_error(
            "launch at login is not supported on this platform",
        ))
    }
}

#[cfg(all(test, target_os = "macos"))]
const NETWORK_SETUP: &str = "/usr/sbin/networksetup";
#[cfg(target_os = "macos")]
mod proxy_runner;
#[cfg(target_os = "macos")]
pub use proxy_runner::SystemProxyRunner;
#[cfg(target_os = "macos")]
use sysproxy::macos::{Networksetup, ProxyType};
#[cfg(not(target_os = "macos"))]
#[derive(Default)]
pub struct SystemProxyRunner;
const SECURITY: &str = "/usr/bin/security";
const OSASCRIPT: &str = "/usr/bin/osascript";

pub struct MacHelperClient {
    socket: PathBuf,
    timeout: std::time::Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HelperTunReadiness {
    Ready,
    NotInstalled,
    Incompatible,
}

impl MacHelperClient {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            timeout: std::time::Duration::from_secs(2),
        }
    }

    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn status(&self) -> HelperStatus {
        match self.exchange(&HelperRequest::Ping {
            protocol_version: PROTOCOL_VERSION,
        }) {
            Ok(HelperResponse::Pong { protocol_version })
                if protocol_version == PROTOCOL_VERSION =>
            {
                HelperStatus::ready(protocol_version)
            }
            Ok(HelperResponse::Pong { protocol_version }) => HelperStatus::Incompatible {
                message: format!(
                    "helper protocol version {protocol_version} is incompatible (expected {PROTOCOL_VERSION}); repair to upgrade"
                ),
                reason: Some(HelperIncompatibilityReason::ProtocolMismatch),
                protocol_version: Some(protocol_version),
                helper_version: None,
            },
            Ok(HelperResponse::Error { code, message }) => {
                let reason = match code.as_str() {
                    "protocol_mismatch" => HelperIncompatibilityReason::ProtocolMismatch,
                    "tun_unsupported" | "managed_core_unsupported" => {
                        HelperIncompatibilityReason::MissingCapability
                    }
                    _ => HelperIncompatibilityReason::Unreachable,
                };
                HelperStatus::incompatible(Some(reason), message)
            }
            Ok(response) => HelperStatus::incompatible(
                Some(HelperIncompatibilityReason::Unreachable),
                format!("unexpected helper response: {response:?}"),
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => HelperStatus::NotInstalled,
            Err(error) => HelperStatus::incompatible(
                Some(HelperIncompatibilityReason::Unreachable),
                error.to_string(),
            ),
        }
    }

    /// helper 自述的能力集（协议版本 + Helper 程序版本 + TUN 生命周期支持）。
    pub fn capabilities(&self) -> Result<HelperCapabilities, AppError> {
        match self.exchange(&HelperRequest::GetCapabilities) {
            Ok(HelperResponse::Capabilities {
                protocol_version,
                helper_version,
                tun_lifecycle,
                tun_fd_lease,
                system_proxy,
                managed_core_tun,
                managed_core_sha256,
                managed_data_dir,
            }) => Ok(HelperCapabilities {
                protocol_version,
                helper_version,
                tun_lifecycle,
                tun_fd_lease,
                system_proxy,
                managed_core_tun,
                managed_core_sha256,
                managed_data_dir,
            }),
            Ok(HelperResponse::Error { code, message }) => Err(helper_call_error(&code, &message)),
            Ok(response) => Err(platform_error(format!(
                "unexpected helper response: {response:?}"
            ))),
            Err(error) => Err(platform_io_error(error)),
        }
    }

    /// 单次探测 helper 是否在线且支持当前平台协议版本的 TUN 能力。
    pub fn tun_lease_readiness(&self) -> HelperTunReadiness {
        self.tun_lease_readiness_for_data_dir(None)
    }

    /// 单次探测 helper 是否在线、支持当前平台协议版本的 TUN 能力，且在 Windows 上
    /// 已授权指定数据目录（当 `expected_data_dir` 为 `Some` 时）。
    pub fn tun_lease_readiness_for_data_dir(
        &self,
        expected_data_dir: Option<&Path>,
    ) -> HelperTunReadiness {
        #[cfg(unix)]
        let _ = expected_data_dir;
        #[cfg(unix)]
        if matches!(
            fs::symlink_metadata(&self.socket),
            Err(error) if error.kind() == io::ErrorKind::NotFound
        ) {
            return HelperTunReadiness::NotInstalled;
        }
        match self.exchange(&HelperRequest::GetCapabilities) {
            Ok(HelperResponse::Capabilities {
                protocol_version,
                tun_fd_lease,
                managed_core_tun,
                managed_data_dir,
                ..
            }) if protocol_version == PROTOCOL_VERSION
                && ((cfg!(windows)
                    && managed_core_tun
                    && expected_data_dir.is_none_or(|dir| {
                        windows_data_dirs_match(dir, managed_data_dir.as_deref())
                    }))
                    || (!cfg!(windows) && tun_fd_lease)) =>
            {
                HelperTunReadiness::Ready
            }
            Ok(_) => HelperTunReadiness::Incompatible,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                HelperTunReadiness::NotInstalled
            }
            Err(_) => HelperTunReadiness::Incompatible,
        }
    }

    /// 请 root helper 在单次 SCPreferences 事务中原子写入系统代理配置。
    pub fn apply_system_proxy(&self, services: &[SystemProxyServicePatch]) -> Result<(), AppError> {
        self.request_proxy_write(services)
            .map_err(|(_, error)| error)
    }

    // Only the fixed reason is safe to log. Helper messages can include network details.
    fn request_proxy_write(
        &self,
        services: &[SystemProxyServicePatch],
    ) -> Result<(), (&'static str, AppError)> {
        match self.exchange(&HelperRequest::ApplySystemProxy {
            services: services.to_vec(),
        }) {
            Ok(HelperResponse::SystemProxyApplied) => Ok(()),
            Ok(HelperResponse::Error { code, message }) => {
                let reason = match code.as_str() {
                    "request_timeout" => "helper_lock_timeout",
                    "unauthorized_peer" => "permission_denied",
                    "system_proxy_unsupported" | "protocol_mismatch" => "unsupported",
                    "invalid_proxy_config" => "invalid_config",
                    _ => "helper_error",
                };
                Err((reason, helper_call_error(&code, &message)))
            }
            Ok(_) => Err((
                "unexpected_reply",
                platform_error("unexpected helper response"),
            )),
            Err(error) => {
                let reason = match error.kind() {
                    io::ErrorKind::NotFound => "not_installed",
                    io::ErrorKind::ConnectionRefused => "unreachable",
                    io::ErrorKind::PermissionDenied => "permission_denied",
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                        return Err((
                            "reply_timeout",
                            AppError::new(
                                ErrorCode::RequestTimeout,
                                "System proxy helper timed out; recovery snapshot retained",
                            ),
                        ));
                    }
                    _ => "transport_error",
                };
                Err((reason, platform_io_error(error)))
            }
        }
    }

    /// 拆除 helper 管理的 TUN 设备；None 表示全部拆除。
    pub fn disable_tun(&self, device: Option<&str>) -> Result<(), AppError> {
        match self.exchange(&HelperRequest::DisableTun {
            device: device.map(str::to_owned),
        }) {
            Ok(HelperResponse::TunDisabled) => Ok(()),
            Ok(HelperResponse::Error { code, message }) => Err(helper_call_error(&code, &message)),
            Ok(response) => Err(platform_error(format!(
                "unexpected helper response: {response:?}"
            ))),
            Err(error) => Err(platform_io_error(error)),
        }
    }

    fn exchange(&self, request: &HelperRequest) -> io::Result<HelperResponse> {
        #[cfg(unix)]
        {
            let mut stream = UnixStream::connect(&self.socket)?;
            stream.set_read_timeout(Some(self.timeout))?;
            stream.set_write_timeout(Some(self.timeout))?;
            serde_json::to_writer(&mut stream, request)?;
            stream.write_all(b"\n")?;
            let mut response = String::new();
            BufReader::new(stream)
                .take(MAX_REQUEST_BYTES)
                .read_line(&mut response)?;
            serde_json::from_str(&response).map_err(io::Error::other)
        }
        #[cfg(windows)]
        {
            exchange_windows_pipe(&self.socket, request, self.timeout)
        }
        #[cfg(all(not(unix), not(windows)))]
        {
            let _ = (request, self.timeout);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "privileged helper is not supported on this platform",
            ))
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperCapabilities {
    pub protocol_version: u32,
    pub helper_version: Option<String>,
    pub tun_lifecycle: bool,
    pub tun_fd_lease: bool,
    pub system_proxy: bool,
    pub managed_core_tun: bool,
    pub managed_core_sha256: Option<String>,
    pub managed_data_dir: Option<String>,
}

/// Evaluate helper capabilities into a structured `HelperStatus`.
///
/// Compatibility checks (protocol version, platform TUN capability, and on Windows
/// the pinned Mihomo core SHA-256 and authorized data directory) produce explicit
/// `Incompatible` reasons so TUN is guided to repair before starting.
/// When everything is compatible but the helper program version is older (or absent
/// on an older v3 helper), returns `Ready` with `upgrade_available: true` so TUN is
/// unaffected while Settings can offer an explicit optional upgrade.
pub(crate) fn evaluate_helper_capabilities(
    caps: &HelperCapabilities,
    bundled_helper_version: &str,
    windows_expected: Option<(Option<&str>, &Path)>,
    require_managed_core_tun: bool,
) -> HelperStatus {
    if caps.protocol_version != PROTOCOL_VERSION {
        return HelperStatus::Incompatible {
            message: format!(
                "helper protocol version {} is incompatible (expected {}); repair to upgrade",
                caps.protocol_version, PROTOCOL_VERSION
            ),
            reason: Some(HelperIncompatibilityReason::ProtocolMismatch),
            protocol_version: Some(caps.protocol_version),
            helper_version: caps.helper_version.clone(),
        };
    }

    let tun_capable = if require_managed_core_tun {
        caps.managed_core_tun
    } else {
        caps.tun_fd_lease
    };
    if !tun_capable {
        return HelperStatus::Incompatible {
            message: if require_managed_core_tun {
                "Repair the Windows privileged helper service to enable managed TUN core".into()
            } else {
                "Repair the helper to enable TUN descriptor leases".into()
            },
            reason: Some(HelperIncompatibilityReason::MissingCapability),
            protocol_version: Some(caps.protocol_version),
            helper_version: caps.helper_version.clone(),
        };
    }

    if let Some((expected_core_sha, expected_data_dir)) = windows_expected {
        if let Some(expected) = expected_core_sha {
            let installed = caps
                .managed_core_sha256
                .as_deref()
                .map(str::to_ascii_lowercase);
            if installed.as_deref() != Some(expected.to_ascii_lowercase().as_str()) {
                return HelperStatus::Incompatible {
                    message: "Repair the Windows privileged helper service to update its pinned Mihomo core".into(),
                    reason: Some(HelperIncompatibilityReason::ManagedCoreMismatch),
                    protocol_version: Some(caps.protocol_version),
                    helper_version: caps.helper_version.clone(),
                };
            }
        }
        if !windows_data_dirs_match(expected_data_dir, caps.managed_data_dir.as_deref()) {
            return HelperStatus::Incompatible {
                message: "Repair the Windows privileged helper service to authorize this Verge data directory".into(),
                reason: Some(HelperIncompatibilityReason::DataDirMismatch),
                protocol_version: Some(caps.protocol_version),
                helper_version: caps.helper_version.clone(),
            };
        }
    }

    let upgrade_available = verge_helper_protocol::helper_version_is_older(
        caps.helper_version.as_deref(),
        bundled_helper_version,
    );
    HelperStatus::Ready {
        protocol_version: caps.protocol_version,
        helper_version: caps.helper_version.clone(),
        bundled_version: (!bundled_helper_version.trim().is_empty())
            .then(|| bundled_helper_version.to_owned()),
        upgrade_available,
    }
}

/// Normalize a Windows data directory path for case-insensitive, separator-insensitive
/// equality comparison between Verge's active `data_dir` and the helper's authorized `--data-dir`.
#[cfg(any(windows, test))]
fn normalize_windows_dir_key(raw: &str) -> Option<String> {
    let stripped = crate::identity::strip_windows_verbatim_prefix(raw.trim());
    let trimmed = stripped.trim_end_matches(['\\', '/']);
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest: Vec<String> = trimmed[2..]
            .split(['\\', '/'])
            .filter(|seg| !seg.is_empty())
            .map(|seg| seg.to_ascii_lowercase())
            .collect();
        if rest.is_empty() || rest.iter().any(|seg| seg == "." || seg == "..") {
            return None;
        }
        return Some(format!("{drive}:\\{}", rest.join("\\")));
    }
    if let Some(unc) = trimmed.strip_prefix(r"\\") {
        let parts: Vec<String> = unc
            .split(['\\', '/'])
            .filter(|seg| !seg.is_empty())
            .map(|seg| seg.to_ascii_lowercase())
            .collect();
        if parts.len() < 3 || parts.iter().any(|seg| seg == "." || seg == "..") {
            return None;
        }
        return Some(format!(r"\\{}", parts.join("\\")));
    }
    None
}

/// Returns `true` iff the Windows helper reported an authorized `--data-dir`
/// matching Verge's active `expected` data directory.
pub(crate) fn windows_data_dirs_match(expected: &Path, reported: Option<&str>) -> bool {
    #[cfg(any(windows, test))]
    {
        let Some(reported) = reported else {
            return false;
        };
        let expected_resolved =
            fs::canonicalize(expected).unwrap_or_else(|_| expected.to_path_buf());
        let expected_key = normalize_windows_dir_key(&expected_resolved.to_string_lossy());
        let reported_key = normalize_windows_dir_key(reported);
        expected_key.is_some() && expected_key == reported_key
    }
    #[cfg(not(any(windows, test)))]
    {
        let _ = (expected, reported);
        true
    }
}

#[cfg(test)]
mod windows_helper_auth_tests {
    use super::{HelperCapabilities, evaluate_helper_capabilities, windows_data_dirs_match};
    use crate::domain::{HelperIncompatibilityReason, HelperStatus};
    use std::path::Path;
    use verge_helper_protocol::PROTOCOL_VERSION;

    #[test]
    fn windows_data_dir_matching_enforces_exact_directory_authorization() {
        let prod = Path::new(r"C:\TestData\Verge");
        assert!(windows_data_dirs_match(prod, Some(r"C:\TestData\Verge")));
        assert!(windows_data_dirs_match(
            prod,
            Some(r"\\?\C:\TestData\Verge\")
        ));
        assert!(windows_data_dirs_match(prod, Some(r"c:/testdata/verge")));
        // Older helpers without managed_data_dir, preview data dirs, and sibling prefixes must fail.
        assert!(!windows_data_dirs_match(prod, None));
        assert!(!windows_data_dirs_match(
            prod,
            Some(r"C:\TestData\Preview\data")
        ));
        assert!(!windows_data_dirs_match(prod, Some(r"C:\TestData\Verge2")));
        assert!(!windows_data_dirs_match(prod, Some(r"C:\")));
    }

    #[test]
    fn helper_upgrade_respects_semver_precedence_and_unknown_versions() {
        for (installed, bundled, expected) in [
            ("v0.2.0-rc.2", "0.2.0-rc.10", true),
            ("0.2.0-rc.1", "0.2.0", true),
            ("0.2.0", "0.2.0-rc.1", false),
            ("0.3.0-dev", "0.2.0", false),
            ("0.2.0+local", "0.2.0+release", false),
            ("V0.1", "0.2.0", true),
            ("unknown", "0.2.0", false),
            ("0.1.0", "unknown", false),
            ("", "0.2.0", true),
        ] {
            assert_eq!(
                verge_helper_protocol::helper_version_is_older(Some(installed), bundled),
                expected,
                "{installed} -> {bundled}"
            );
        }
    }

    #[test]
    fn evaluate_helper_capabilities_classifies_versions_and_explicit_reasons() {
        let unix_caps = HelperCapabilities {
            protocol_version: PROTOCOL_VERSION,
            helper_version: Some("0.1.0".into()),
            tun_lifecycle: true,
            tun_fd_lease: true,
            system_proxy: true,
            managed_core_tun: false,
            managed_core_sha256: None,
            managed_data_dir: None,
        };
        assert_eq!(
            evaluate_helper_capabilities(&unix_caps, "0.1.0", None, false),
            HelperStatus::Ready {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some("0.1.0".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: false,
            }
        );

        // Compatible older version (and legacy v3 without helper_version) stays Ready
        // with optional upgrade flag set so TUN is unaffected.
        let mut older_unix = unix_caps.clone();
        older_unix.helper_version = Some("0.0.9".into());
        assert_eq!(
            evaluate_helper_capabilities(&older_unix, "0.1.0", None, false),
            HelperStatus::Ready {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some("0.0.9".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: true,
            }
        );
        let mut legacy_v3 = unix_caps.clone();
        legacy_v3.helper_version = None;
        assert_eq!(
            evaluate_helper_capabilities(&legacy_v3, "0.1.0", None, false),
            HelperStatus::Ready {
                protocol_version: PROTOCOL_VERSION,
                helper_version: None,
                bundled_version: Some("0.1.0".into()),
                upgrade_available: true,
            }
        );

        // Newer installed helper does not prompt downgrade.
        let mut newer_unix = unix_caps.clone();
        newer_unix.helper_version = Some("0.2.0".into());
        assert_eq!(
            evaluate_helper_capabilities(&newer_unix, "0.1.0", None, false),
            HelperStatus::Ready {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some("0.2.0".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: false,
            }
        );

        // Protocol mismatch & missing TUN capability produce explicit reasons.
        let mut old_proto = unix_caps.clone();
        old_proto.protocol_version = 2;
        assert!(matches!(
            evaluate_helper_capabilities(&old_proto, "0.1.0", None, false),
            HelperStatus::Incompatible {
                reason: Some(HelperIncompatibilityReason::ProtocolMismatch),
                protocol_version: Some(2),
                ..
            }
        ));
        let mut no_lease = unix_caps;
        no_lease.tun_fd_lease = false;
        assert!(matches!(
            evaluate_helper_capabilities(&no_lease, "0.1.0", None, false),
            HelperStatus::Incompatible {
                reason: Some(HelperIncompatibilityReason::MissingCapability),
                ..
            }
        ));

        // Windows checks: compatible older version -> Ready + optional upgrade;
        // core mismatch or data dir mismatch -> explicit Incompatible reason.
        let sha = "a".repeat(64);
        let data_dir = Path::new(r"C:\TestData\Verge");
        let win_caps = HelperCapabilities {
            protocol_version: PROTOCOL_VERSION,
            helper_version: Some("0.0.9".into()),
            tun_lifecycle: false,
            tun_fd_lease: false,
            system_proxy: false,
            managed_core_tun: true,
            managed_core_sha256: Some(sha.clone()),
            managed_data_dir: Some(r"C:\TestData\Verge".into()),
        };
        assert_eq!(
            evaluate_helper_capabilities(
                &win_caps,
                "0.1.0",
                Some((Some(sha.as_str()), data_dir)),
                true,
            ),
            HelperStatus::Ready {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some("0.0.9".into()),
                bundled_version: Some("0.1.0".into()),
                upgrade_available: true,
            }
        );

        let wrong_sha = "b".repeat(64);
        assert!(matches!(
            evaluate_helper_capabilities(
                &win_caps,
                "0.1.0",
                Some((Some(wrong_sha.as_str()), data_dir)),
                true,
            ),
            HelperStatus::Incompatible {
                reason: Some(HelperIncompatibilityReason::ManagedCoreMismatch),
                ..
            }
        ));

        let other_dir = Path::new(r"C:\TestData\Preview\data");
        assert!(matches!(
            evaluate_helper_capabilities(
                &win_caps,
                "0.1.0",
                Some((Some(sha.as_str()), other_dir)),
                true,
            ),
            HelperStatus::Incompatible {
                reason: Some(HelperIncompatibilityReason::DataDirMismatch),
                ..
            }
        ));

        let mut win_no_tun = win_caps;
        win_no_tun.managed_core_tun = false;
        assert!(matches!(
            evaluate_helper_capabilities(
                &win_no_tun,
                "0.1.0",
                Some((Some(sha.as_str()), data_dir)),
                true,
            ),
            HelperStatus::Incompatible {
                reason: Some(HelperIncompatibilityReason::MissingCapability),
                ..
            }
        ));
    }
}

impl HelperCapabilities {
    pub fn supports_platform_tun(&self) -> bool {
        if cfg!(windows) {
            self.managed_core_tun
        } else {
            self.tun_fd_lease
        }
    }
}

#[cfg(windows)]
pub(crate) fn open_windows_helper_pipe(
    pipe: &Path,
    timeout: std::time::Duration,
) -> io::Result<fs::File> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

    // Match the server's least-privilege SDDL (FILE_GENERIC_READ | FILE_GENERIC_WRITE
    // minus FILE_CREATE_PIPE_INSTANCE = 0x0012019b) so standard users never get ACCESS_DENIED.
    const PIPE_CLIENT_ACCESS: u32 = 0x0012_019b;

    let deadline = std::time::Instant::now() + timeout;
    loop {
        match fs::OpenOptions::new()
            .access_mode(PIPE_CLIENT_ACCESS)
            .open(pipe)
        {
            Ok(file) => return Ok(file),
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "timed out waiting for Windows helper pipe",
                    ));
                }
                let wide: Vec<u16> = pipe
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let wait_ms = remaining.as_millis().clamp(1, 500) as u32;
                unsafe {
                    let _ = WaitNamedPipeW(wide.as_ptr(), wait_ms);
                }
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(windows)]
pub(crate) fn read_windows_pipe_line(
    file: &mut fs::File,
    timeout: std::time::Duration,
) -> io::Result<String> {
    use std::io::Read as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;

    let deadline = std::time::Instant::now() + timeout;
    let handle = file.as_raw_handle() as HANDLE;
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for Windows helper pipe response",
            ));
        }
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            if !bytes.is_empty() {
                break;
            }
            return Err(io::Error::last_os_error());
        }
        if avail == 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            continue;
        }
        match file.read(&mut byte)? {
            0 => break,
            _ => {
                bytes.push(byte[0]);
                if bytes.len() as u64 > verge_helper_protocol::MAX_REQUEST_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Windows helper response exceeded maximum frame size",
                    ));
                }
                if byte[0] == b'\n' {
                    break;
                }
            }
        }
    }
    String::from_utf8(bytes).map_err(io::Error::other)
}

#[cfg(windows)]
fn exchange_windows_pipe(
    pipe: &Path,
    request: &HelperRequest,
    timeout: std::time::Duration,
) -> io::Result<HelperResponse> {
    let mut file = open_windows_helper_pipe(pipe, timeout)?;
    let mut payload = serde_json::to_vec(request).map_err(io::Error::other)?;
    payload.push(b'\n');
    file.write_all(&payload)?;
    let response = read_windows_pipe_line(&mut file, timeout)?;
    serde_json::from_str(&response).map_err(io::Error::other)
}

/// 应用层面对的 helper 抽象：状态、能力、TUN 生命周期。
/// 真实实现是 MacHelperClient；测试注入 fake。
pub trait HelperControl {
    fn status(&self) -> HelperStatus;
    fn tun_supported(&self) -> Result<bool, AppError>;
    fn disable_tun(&self, device: Option<&str>) -> Result<(), AppError>;
}

impl HelperControl for MacHelperClient {
    fn status(&self) -> HelperStatus {
        MacHelperClient::status(self)
    }

    fn tun_supported(&self) -> Result<bool, AppError> {
        Ok(self.capabilities()?.tun_lifecycle)
    }

    fn disable_tun(&self, device: Option<&str>) -> Result<(), AppError> {
        MacHelperClient::disable_tun(self, device)
    }
}

fn helper_call_error(code: &str, message: &str) -> AppError {
    let code = match code {
        "unauthorized_peer" => ErrorCode::PermissionDenied,
        _ => ErrorCode::PlatformFailed,
    };
    AppError::new(code, format!("helper: {message}"))
}

#[derive(Debug)]
pub struct SingleInstance {
    _lock: File,
}

impl SingleInstance {
    pub fn acquire(data_directory: impl AsRef<Path>) -> Result<Self, AppError> {
        let paths = crate::config::DataPaths::new(data_directory.as_ref());
        paths
            .ensure_private_runtime_dir()
            .map_err(platform_io_error)?;
        let path = paths.daemon_lock();
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(platform_io_error)?;
        lock.try_lock_exclusive().map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock
                || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
            {
                AppError::new(
                    ErrorCode::Conflict,
                    format!("another Verge instance is already running: {error}"),
                )
            } else {
                platform_io_error(error)
            }
        })?;
        Ok(Self { _lock: lock })
    }
}

pub struct MacKeychain<R> {
    runner: R,
    service: String,
}

impl<R: CommandRunner> MacKeychain<R> {
    pub fn new(runner: R, service: impl Into<String>) -> Result<Self, AppError> {
        let service = service.into();
        validate_argument("keychain service", &service)?;
        Ok(Self { runner, service })
    }

    pub fn set(&mut self, account: &str, secret: &str) -> Result<(), AppError> {
        validate_argument("keychain account", account)?;
        validate_secret(secret)?;
        #[cfg(not(target_os = "macos"))]
        if self.runner.uses_local_keychain_fallback() {
            return local_keychain_set(&self.service, account, secret);
        }
        self.runner.run(
            SECURITY,
            &strings(&[
                "add-generic-password",
                "-U",
                "-a",
                account,
                "-s",
                &self.service,
                "-w",
                secret,
            ]),
        )?;
        Ok(())
    }

    pub fn get(&mut self, account: &str) -> Result<String, AppError> {
        validate_argument("keychain account", account)?;
        #[cfg(not(target_os = "macos"))]
        if self.runner.uses_local_keychain_fallback() {
            return local_keychain_get(&self.service, account);
        }
        self.runner
            .run(
                SECURITY,
                &strings(&[
                    "find-generic-password",
                    "-a",
                    account,
                    "-s",
                    &self.service,
                    "-w",
                ]),
            )
            .map(|value| value.trim_end_matches(['\r', '\n']).to_owned())
    }

    pub fn delete(&mut self, account: &str) -> Result<(), AppError> {
        validate_argument("keychain account", account)?;
        #[cfg(not(target_os = "macos"))]
        if self.runner.uses_local_keychain_fallback() {
            return local_keychain_delete(&self.service, account);
        }
        self.runner.run(
            SECURITY,
            &strings(&[
                "delete-generic-password",
                "-a",
                account,
                "-s",
                &self.service,
            ]),
        )?;
        Ok(())
    }
}

#[cfg(not(target_os = "macos"))]
fn local_keychain_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(dir) = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .filter(|value| !value.is_empty())
    {
        return PathBuf::from(dir).join("Verge").join("secrets");
    }
    #[cfg(not(windows))]
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(dir).join("verge").join("secrets");
    }
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
    {
        return PathBuf::from(home)
            .join(".config")
            .join("verge")
            .join("secrets");
    }
    std::env::temp_dir().join("verge-secrets")
}

#[cfg(not(target_os = "macos"))]
fn local_keychain_path(dir: &Path, service: &str, account: &str) -> PathBuf {
    use sha2::{Digest as _, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(service.as_bytes());
    hasher.update([0_u8]);
    hasher.update(account.as_bytes());
    dir.join(format!("{}.secret", hex::encode(hasher.finalize())))
}

#[cfg(not(target_os = "macos"))]
fn verify_secure_secret_dir(dir: &Path) -> Result<(), AppError> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "secret storage directory must not be a symlink",
            ));
        }
    } else {
        fs::create_dir_all(dir).map_err(platform_io_error)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(platform_io_error)?;
        let meta = fs::symlink_metadata(dir).map_err(platform_io_error)?;
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "secret storage directory must not be a symlink",
            ));
        }
        if (meta.permissions().mode() & 0o077) != 0 {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "secret storage directory permissions must be owner-only (0700)",
            ));
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn reject_symlink_path(path: &Path) -> Result<(), AppError> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            "secret storage file must not be a symlink",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn atomic_replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(
            existing_file_name: *const u16,
            new_file_name: *const u16,
            flags: u32,
        ) -> i32;
    }

    let src: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let moved = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(all(any(not(target_os = "macos"), test), not(windows)))]
fn atomic_replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(not(target_os = "macos"))]
fn local_keychain_set(service: &str, account: &str, secret: &str) -> Result<(), AppError> {
    let dir = local_keychain_dir();
    verify_secure_secret_dir(&dir)?;
    let path = local_keychain_path(&dir, service, account);
    reject_symlink_path(&path)?;
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(platform_error)?;
    let temporary = dir.join(format!("{}.tmp", hex::encode(nonce)));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = (|| -> io::Result<()> {
        let mut file = options.open(&temporary)?;
        file.write_all(secret.as_bytes())?;
        file.sync_all()?;
        drop(file);
        atomic_replace_file(&temporary, &path)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(platform_io_error(error));
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn local_keychain_get(service: &str, account: &str) -> Result<String, AppError> {
    let dir = local_keychain_dir();
    reject_symlink_path(&dir)?;
    let path = local_keychain_path(&dir, service, account);
    reject_symlink_path(&path)?;
    let secret = fs::read_to_string(&path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            AppError::new(ErrorCode::NotFound, "keychain secret not found")
        } else {
            platform_io_error(error)
        }
    })?;
    Ok(secret.trim_end_matches(['\r', '\n']).to_owned())
}

#[cfg(not(target_os = "macos"))]
fn local_keychain_delete(service: &str, account: &str) -> Result<(), AppError> {
    let dir = local_keychain_dir();
    reject_symlink_path(&dir)?;
    let path = local_keychain_path(&dir, service, account);
    reject_symlink_path(&path)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(platform_io_error(error)),
    }
}

pub struct MacNotifier<R> {
    runner: R,
}

impl<R: CommandRunner> MacNotifier<R> {
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    pub fn notify(&mut self, title: &str, body: &str) -> Result<(), AppError> {
        validate_argument("notification title", title)?;
        validate_argument("notification body", body)?;
        #[cfg(target_os = "macos")]
        {
            const SCRIPT: &str = "on run argv\n display notification (item 2 of argv) with title (item 1 of argv)\nend run";
            self.runner
                .run(OSASCRIPT, &strings(&["-e", SCRIPT, "--", title, body]))?;
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            self.runner.run(
                "notify-send",
                &strings(&["--app-name", "Verge", "--", title, body]),
            )?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            let _ = &mut self.runner;
            if tray_windows::show_windows_tray_balloon(title, body)
                || tray_windows::show_windows_standalone_balloon(title, body)
            {
                Ok(())
            } else {
                Err(platform_error(
                    "failed to display Windows desktop notification",
                ))
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = &mut self.runner;
            Ok(())
        }
    }
}

fn validate_argument(name: &str, value: &str) -> Result<(), AppError> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{name} must be non-empty and contain no control characters"),
        ));
    }
    Ok(())
}

fn validate_secret(secret: &str) -> Result<(), AppError> {
    if secret.is_empty() || secret.contains('\0') {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "keychain secret must be non-empty and contain no NUL byte",
        ));
    }
    Ok(())
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub trait CommandRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<String, AppError>;

    /// Run a command while preserving its exit status code, stdout, and stderr.
    fn run_status(&mut self, program: &str, args: &[String]) -> Result<CommandOutput, AppError> {
        match self.run(program, args) {
            Ok(stdout) => Ok(CommandOutput {
                exit_code: Some(0),
                stdout,
                stderr: String::new(),
            }),
            Err(error) => Ok(CommandOutput {
                exit_code: None,
                stdout: String::new(),
                stderr: error.message,
            }),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn uses_local_keychain_fallback(&self) -> bool {
        false
    }
}

/// Availability of native OS system-proxy management in the current environment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SystemProxySupport {
    pub supported: bool,
    /// Native backend identifier when available (`"macos"`, `"wininet"`, `"gnome"`, `"kde"`).
    pub backend: Option<&'static str>,
    /// Human-readable reason when `supported` is `false`.
    pub reason: Option<String>,
}

impl SystemProxySupport {
    pub fn is_supported(&self) -> bool {
        self.supported
    }
}

/// Probe whether native OS system-proxy management is supported in the current
/// desktop/session environment (e.g. GNOME/KDE with required CLI tools on Linux).
pub fn system_proxy_support() -> SystemProxySupport {
    #[cfg(target_os = "macos")]
    {
        SystemProxySupport {
            supported: true,
            backend: Some("macos"),
            reason: None,
        }
    }
    #[cfg(target_os = "windows")]
    {
        SystemProxySupport {
            supported: true,
            backend: Some("wininet"),
            reason: None,
        }
    }
    #[cfg(target_os = "linux")]
    {
        desktop_proxy::linux_system_proxy_support()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        SystemProxySupport {
            supported: false,
            backend: None,
            reason: Some("system proxy management is not supported on this platform".into()),
        }
    }
}

/// Application-facing system proxy port. Platform implementations keep their
/// native command and recovery details behind this interface.
pub trait SystemProxyPlatform {
    fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError>;
    /// Return the transaction's own pre-write snapshot for settings-save rollback.
    fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        let previous = self.state(services)?;
        self.configure(services, target)
            .map(|state| (previous, state))
    }
    fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError>;
    fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError>;
    fn recovery_pending(&self) -> bool;
    fn list_network_services(&mut self) -> Result<Vec<String>, AppError>;
    fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError>;
    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError>;
    /// Restore only if the pending record belongs to this daemon instance and the live
    /// OS proxy still matches what this instance configured.
    fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        self.recover_pending()
    }
    /// Restore a stale recovery record from a previous crashed daemon on startup only
    /// if the live OS proxy still matches the applied target (preserving user changes).
    fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        self.recover_pending()
    }
}

#[derive(Default)]
pub struct ProcessRunner;

impl CommandRunner for ProcessRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<String, AppError> {
        let output = self.run_status(program, args)?;
        if output.exit_code != Some(0) {
            let detail = output.stderr.trim();
            return Err(if !detail.is_empty() {
                platform_error(detail)
            } else if let Some(code) = output.exit_code {
                platform_error(format!("{program} exited with status {code}"))
            } else {
                platform_error(format!("{program} terminated by signal"))
            });
        }
        Ok(output.stdout)
    }

    fn run_status(&mut self, program: &str, args: &[String]) -> Result<CommandOutput, AppError> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(platform_io_error)?;
        let stdout = String::from_utf8(output.stdout).map_err(platform_error)?;
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        Ok(CommandOutput {
            exit_code: output.status.code(),
            stdout,
            stderr,
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn uses_local_keychain_fallback(&self) -> bool {
        true
    }
}

#[cfg(target_os = "macos")]
pub struct MacSystemProxy<R> {
    runner: R,
    read_only: bool,
    recovery_path: PathBuf,
    native_snapshot: bool,
    helper: Option<MacHelperClient>,
    log_tx: Option<std::sync::mpsc::SyncSender<crate::domain::LogEvent>>,
}

#[cfg(target_os = "macos")]
impl MacSystemProxy<SystemProxyRunner> {
    pub fn system(recovery_path: impl Into<PathBuf>) -> Self {
        Self {
            native_snapshot: true,
            ..Self::new(SystemProxyRunner, recovery_path)
        }
    }

    pub fn system_with_helper(
        recovery_path: impl Into<PathBuf>,
        helper_socket: impl Into<PathBuf>,
    ) -> Self {
        Self::system(recovery_path).with_helper(helper_socket)
    }
}

#[cfg(target_os = "macos")]
impl<R: sysproxy::macos::CommandRunner> MacSystemProxy<R> {
    pub fn new(runner: R, recovery_path: impl Into<PathBuf>) -> Self {
        Self {
            runner,
            recovery_path: recovery_path.into(),
            read_only: false,
            native_snapshot: false,
            helper: None,
            log_tx: None,
        }
    }

    pub(crate) fn with_log_sender(
        mut self,
        tx: std::sync::mpsc::SyncSender<crate::domain::LogEvent>,
    ) -> Self {
        self.log_tx = Some(tx);
        self
    }

    // Only fixed phase, backend and reason labels go to disk and the daemon.
    // A full diagnostics queue must never block a proxy write.
    fn log_proxy(&self, level: &str, message: impl std::fmt::Display) {
        let payload = format!("[{level}] {message}");
        eprintln!("[verge] {payload}");
        if let Some(tx) = &self.log_tx {
            let _ = tx.try_send(crate::domain::LogEvent {
                source: crate::domain::LogSource::App,
                level: level.to_owned(),
                payload,
            });
        }
    }

    pub fn with_helper(mut self, helper_socket: impl Into<PathBuf>) -> Self {
        // Leave room for commit, apply and reply after the shared lock budget.
        let timeout =
            verge_helper_protocol::SYSTEM_PROXY_LOCK_BUDGET + std::time::Duration::from_secs(2);
        self.helper = Some(MacHelperClient::new(helper_socket).with_timeout(timeout));
        self
    }

    pub fn active_network_services(&mut self) -> Result<Vec<String>, AppError> {
        if self.native_snapshot
            && let Ok(services) = proxy_snapshot::active_services()
            && !services.is_empty()
        {
            return Ok(services);
        }
        self.list_network_services()
    }

    pub fn set_read_only(&mut self) {
        self.read_only = true;
    }

    pub fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        validate_services(services)?;
        if self.native_snapshot {
            match proxy_snapshot::read(services) {
                Ok(states) => {
                    return Ok(SystemProxyState {
                        services: states,
                        recovery_pending: self.recovery_pending(),
                    });
                }
                Err(_) => self.log_proxy(
                    "warning",
                    "Native proxy snapshot unavailable; using networksetup",
                ),
            }
        }
        let mut states = Vec::with_capacity(services.len());
        for service in services {
            states.push(self.snapshot(service)?);
        }
        Ok(SystemProxyState {
            services: states,
            recovery_pending: self.recovery_pending(),
        })
    }

    pub fn recovery_pending(&self) -> bool {
        !self.read_only && self.recovery_path.is_file()
    }

    pub fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        Networksetup::new(&mut self.runner)
            .list_network_services()
            .map_err(platform_error)
    }

    /// Retarget only enabled listeners that still point to Verge's previous endpoints.
    /// apply_change retains the original recovery record and rolls back partial writes.
    pub fn remap_endpoints(
        &mut self,
        services: &[String],
        old_http: &ProxyEndpoint,
        old_socks: Option<&ProxyEndpoint>,
        new: &ProxyEndpoint,
    ) -> Result<(), AppError> {
        if !self.recovery_path.exists() {
            return Ok(());
        }
        let state = self.state(services)?;
        self.apply_change(services, |proxy, service| {
            let current = state
                .services
                .iter()
                .find(|s| s.service == service)
                .expect("queried service");
            for (protocol, value, old) in [
                (ProxyType::Http, &current.web, Some(old_http)),
                (ProxyType::Https, &current.secure_web, Some(old_http)),
                (ProxyType::Socks, &current.socks, old_socks),
            ] {
                if value.enabled && old == Some(&value.endpoint) && value.endpoint != *new {
                    proxy.set_protocol(
                        protocol,
                        service,
                        &ProxyProtocolState {
                            enabled: true,
                            endpoint: new.clone(),
                        },
                    )?;
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        if self.recovery_pending() {
            let previous = read_recovery(&self.recovery_path)?;
            let names = previous
                .services
                .iter()
                .map(|s| s.service.clone())
                .collect::<Vec<_>>();
            // A fresh snapshot permits delta writes. Crash recovery and rollback retain
            // the unconditional path, including when the current OS state is unreadable.
            let started = std::time::Instant::now();
            let current = self.state(&names).ok();
            self.log_proxy_phase("restore_snapshot", started);
            let mut restored = self.restore_services_from(&previous.services, current.as_ref())?;
            remove_recovery(&self.recovery_path)?;
            restored.recovery_pending = false;
            return Ok(restored);
        }
        // A proxy may have been enabled outside Verge. Turning it off must also work
        // without a Verge recovery file. The master switch includes SOCKS and PAC.
        let (_, mut state) = self.apply_change_checked(
            services,
            |proxy, previous| {
                let patches: Vec<_> = previous
                    .services
                    .iter()
                    .filter(|s| {
                        s.web.enabled
                            || s.secure_web.enabled
                            || s.socks.enabled
                            || s.auto_proxy.enabled
                    })
                    .map(|s| {
                        let mut next = s.clone();
                        next.web.enabled = false;
                        next.secure_web.enabled = false;
                        next.socks.enabled = false;
                        next.auto_proxy.enabled = false;
                        service_patch(&next)
                    })
                    .collect();
                proxy.try_helper_apply(&patches)
            },
            |proxy, current| {
                for (protocol, old) in [
                    (ProxyType::Http, &current.web),
                    (ProxyType::Https, &current.secure_web),
                    (ProxyType::Socks, &current.socks),
                ] {
                    if old.enabled {
                        proxy.set_protocol_enabled(protocol, &current.service, false)?;
                    }
                }
                if current.auto_proxy.enabled {
                    proxy.set_auto_proxy_enabled(&current.service, false)?;
                }
                Ok(())
            },
            |state| {
                if state.services.iter().any(|service| {
                    service.web.enabled
                        || service.secure_web.enabled
                        || service.socks.enabled
                        || service.auto_proxy.enabled
                }) {
                    Err(platform_error(
                        "system proxy remained enabled after disabling it",
                    ))
                } else {
                    Ok(())
                }
            },
        )?;
        remove_recovery(&self.recovery_path)?;
        state.recovery_pending = false;
        Ok(state)
    }

    pub fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        let previous = read_recovery(&self.recovery_path)?;
        let current = if self.native_snapshot {
            let names: Vec<String> = previous
                .services
                .iter()
                .map(|s| s.service.clone())
                .collect();
            let started = std::time::Instant::now();
            let snapshot = proxy_snapshot::read(&names)
                .ok()
                .map(|services| SystemProxyState {
                    services,
                    recovery_pending: true,
                });
            self.log_proxy_phase("restore_snapshot", started);
            snapshot
        } else {
            None
        };
        let mut restored = self.restore_services_from(&previous.services, current.as_ref())?;
        remove_recovery(&self.recovery_path)?;
        restored.recovery_pending = false;
        Ok(restored)
    }

    pub fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        self.configure_with_snapshot(services, target)
            .map(|(_, state)| state)
    }

    fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        if let SystemProxyTarget::Manual { endpoint, bypass } = target {
            ProxyEndpoint::new(&endpoint.host, endpoint.port)?;
            for domain in bypass {
                validate_argument("proxy bypass domain", domain)?;
            }
        }
        if let SystemProxyTarget::Pac { url } = target {
            validate_argument("PAC URL", url)?;
        }
        self.apply_change_checked(
            services,
            |proxy, previous| {
                let patches: Vec<_> = previous
                    .services
                    .iter()
                    .filter_map(|current| target_service_patch(current, target))
                    .collect();
                proxy.try_helper_apply(&patches)
            },
            |proxy, current| match target {
                SystemProxyTarget::Manual { endpoint, bypass } => {
                    let service = &current.service;
                    if current.auto_proxy.enabled {
                        proxy.set_auto_proxy_enabled(service, false)?;
                    }
                    for (protocol, old) in [
                        (ProxyType::Http, &current.web),
                        (ProxyType::Https, &current.secure_web),
                        (ProxyType::Socks, &current.socks),
                    ] {
                        proxy.change_protocol(
                            protocol,
                            service,
                            old,
                            &ProxyProtocolState {
                                enabled: true,
                                endpoint: endpoint.clone(),
                            },
                        )?;
                    }
                    if &current.bypass != bypass {
                        proxy.apply_bypass(service, bypass)?;
                    }
                    Ok(())
                }
                SystemProxyTarget::Pac { url } => {
                    let service = &current.service;
                    for (protocol, old) in [
                        (ProxyType::Http, &current.web),
                        (ProxyType::Https, &current.secure_web),
                        (ProxyType::Socks, &current.socks),
                    ] {
                        if old.enabled {
                            proxy.set_protocol_enabled(protocol, service, false)?;
                        }
                    }
                    if current.auto_proxy.url.as_ref() != Some(url) {
                        proxy.apply_auto_proxy(
                            service,
                            &AutoProxyState {
                                enabled: true,
                                url: Some(url.clone()),
                            },
                        )?;
                    } else if !current.auto_proxy.enabled {
                        proxy.set_auto_proxy_enabled(service, true)?;
                    }
                    Ok(())
                }
            },
            |state| {
                if target.matches(state) {
                    Ok(())
                } else {
                    Err(platform_error(
                        "system proxy did not match the requested configuration after applying it",
                    ))
                }
            },
        )
    }

    /// 快照当前状态，逐个网络服务应用变更，失败时按快照回滚。
    /// 恢复记录只在不存在时写入（记录永远是首个变更前的用户原始状态），
    /// 也只有本调用创建它时才会在回滚成功后移除。
    fn apply_change(
        &mut self,
        services: &[String],
        mut apply: impl FnMut(&mut Self, &str) -> Result<(), AppError>,
    ) -> Result<SystemProxyState, AppError> {
        self.apply_change_checked(
            services,
            |_, _| Ok(ProxyWrite::Networksetup("port_remap")),
            |proxy, current| apply(proxy, &current.service),
            |_| Ok(()),
        )
        .map(|(_, state)| state)
    }

    fn apply_change_checked(
        &mut self,
        services: &[String],
        try_batch: impl FnOnce(&Self, &SystemProxyState) -> Result<ProxyWrite, AppError>,
        mut apply: impl FnMut(&mut Self, &SystemProxyServiceState) -> Result<(), AppError>,
        verify: impl FnOnce(&SystemProxyState) -> Result<(), AppError>,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        validate_services(services)?;
        let started = std::time::Instant::now();
        let previous = self.state(services)?;
        self.log_proxy_phase("snapshot", started);
        let created_record = !self.recovery_path.exists();
        let mut replaced_record: Option<SystemProxyState> = None;
        if created_record {
            write_recovery(&self.recovery_path, &previous)?;
        } else if let Ok(mut existing) = read_recovery(&self.recovery_path) {
            let before = existing.clone();
            let mut added = false;
            for service in &previous.services {
                if !existing
                    .services
                    .iter()
                    .any(|saved| saved.service == service.service)
                {
                    existing.services.push(service.clone());
                    added = true;
                }
            }
            if added {
                write_recovery(&self.recovery_path, &existing)?;
                replaced_record = Some(before);
            }
        }
        // A missing reply does not cancel the Helper. Keep the recovery record and
        // return before either the fallback or rollback can race a late commit.
        let started = std::time::Instant::now();
        let method = self.try_batch_logged("write", started, try_batch(self, &previous))?;
        let result = (|| {
            let write = if matches!(method, ProxyWrite::Networksetup(_)) {
                previous
                    .services
                    .iter()
                    .try_for_each(|current| apply(self, current))
            } else {
                Ok(())
            };
            self.log_proxy_write("write", started, method, write.is_ok());
            write?;
            let started = std::time::Instant::now();
            let state = self.state(services)?;
            verify(&state)?;
            self.log_proxy_phase("verify", started);
            Ok(state)
        })();
        match result {
            Ok(state) => Ok((previous, state)),
            Err(cause) => match self.restore_services(&previous.services) {
                Ok(_) => {
                    if created_record {
                        remove_recovery(&self.recovery_path)?;
                    } else if let Some(original) = replaced_record {
                        write_recovery(&self.recovery_path, &original)?;
                    }
                    Err(cause)
                }
                Err(rollback) => Err(platform_error(format!(
                    "system proxy apply failed: {cause}; rollback failed: {rollback}"
                ))),
            },
        }
    }

    fn snapshot(&mut self, service: &str) -> Result<SystemProxyServiceState, AppError> {
        Ok(SystemProxyServiceState {
            service: service.to_owned(),
            web: self.get_protocol(ProxyType::Http, service)?,
            secure_web: self.get_protocol(ProxyType::Https, service)?,
            socks: self.get_protocol(ProxyType::Socks, service)?,
            auto_proxy: self.get_auto_proxy(service)?,
            bypass: self.get_bypass(service)?,
        })
    }

    fn try_helper_apply(
        &self,
        patches: &[SystemProxyServicePatch],
    ) -> Result<ProxyWrite, AppError> {
        if patches.is_empty() {
            return Ok(ProxyWrite::Unchanged);
        }
        let Some(helper) = &self.helper else {
            return Ok(ProxyWrite::Networksetup("not_configured"));
        };
        match helper.request_proxy_write(patches) {
            Ok(()) => Ok(ProxyWrite::Helper),
            Err((_, error)) if error.code == ErrorCode::RequestTimeout => Err(error),
            Err((reason, _)) => Ok(ProxyWrite::Networksetup(reason)),
        }
    }

    fn try_batch_logged(
        &self,
        phase: &str,
        started: std::time::Instant,
        result: Result<ProxyWrite, AppError>,
    ) -> Result<ProxyWrite, AppError> {
        result.inspect_err(|_| self.log_proxy_write(phase, started, ProxyWrite::Helper, false))
    }

    fn log_proxy_write(
        &self,
        phase: &str,
        started: std::time::Instant,
        method: ProxyWrite,
        success: bool,
    ) {
        if self.native_snapshot {
            let (backend, reason) = match method {
                ProxyWrite::Unchanged => ("unchanged", "none"),
                ProxyWrite::Helper if success => ("helper", "none"),
                ProxyWrite::Helper => ("helper", "reply_timeout"),
                ProxyWrite::Networksetup(reason) => ("networksetup", reason),
            };
            self.log_proxy(if success { "info" } else { "error" }, format_args!(
                "System proxy phase={phase}, elapsed_ms={}, backend={backend}, reason={reason}, success={success}",
                started.elapsed().as_millis()
            ));
        }
    }

    fn log_proxy_phase(&self, phase: &str, started: std::time::Instant) {
        if self.native_snapshot {
            self.log_proxy(
                "info",
                format_args!(
                    "System proxy phase={phase}, elapsed_ms={}",
                    started.elapsed().as_millis()
                ),
            );
        }
    }

    fn get_protocol(
        &mut self,
        protocol: ProxyType,
        service: &str,
    ) -> Result<ProxyProtocolState, AppError> {
        let proxy = Networksetup::new(&mut self.runner)
            .get_proxy(protocol, service)
            .map_err(platform_error)?;
        Ok(ProxyProtocolState {
            enabled: proxy.enable,
            endpoint: ProxyEndpoint {
                host: proxy.host,
                port: proxy.port,
            },
        })
    }

    fn get_auto_proxy(&mut self, service: &str) -> Result<AutoProxyState, AppError> {
        let proxy = Networksetup::new(&mut self.runner)
            .get_auto_proxy(service)
            .map_err(platform_error)?;
        Ok(AutoProxyState {
            enabled: proxy.enable,
            url: (!proxy.url.is_empty()).then_some(proxy.url),
        })
    }

    fn get_bypass(&mut self, service: &str) -> Result<Vec<String>, AppError> {
        let bypass = Networksetup::new(&mut self.runner)
            .get_bypass(service)
            .map_err(platform_error)?;
        Ok(bypass
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect())
    }

    fn set_protocol_enabled(
        &mut self,
        protocol: ProxyType,
        service: &str,
        enabled: bool,
    ) -> Result<(), AppError> {
        Networksetup::new(&mut self.runner)
            .set_proxy_enabled(protocol, service, enabled)
            .map_err(platform_error)
    }

    fn set_auto_proxy_enabled(&mut self, service: &str, enabled: bool) -> Result<(), AppError> {
        Networksetup::new(&mut self.runner)
            .set_auto_proxy_enabled(service, enabled)
            .map_err(platform_error)
    }

    fn change_protocol(
        &mut self,
        protocol: ProxyType,
        service: &str,
        previous: &ProxyProtocolState,
        next: &ProxyProtocolState,
    ) -> Result<(), AppError> {
        if previous.endpoint != next.endpoint {
            self.set_protocol(protocol, service, next)
        } else if previous.enabled != next.enabled {
            self.set_protocol_enabled(protocol, service, next.enabled)
        } else {
            Ok(())
        }
    }

    fn restore_services(
        &mut self,
        states: &[SystemProxyServiceState],
    ) -> Result<SystemProxyState, AppError> {
        self.restore_services_from(states, None)
    }

    fn restore_services_from(
        &mut self,
        states: &[SystemProxyServiceState],
        current: Option<&SystemProxyState>,
    ) -> Result<SystemProxyState, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        validate_services(
            &states
                .iter()
                .map(|state| state.service.clone())
                .collect::<Vec<_>>(),
        )?;
        let mut errors = Vec::new();
        let started = std::time::Instant::now();
        let patches: Vec<_> = states
            .iter()
            .filter(|state| {
                let old =
                    current.and_then(|s| s.services.iter().find(|s| s.service == state.service));
                old.is_none_or(|before| {
                    !restored_protocol_matches(&state.web, &before.web)
                        || !restored_protocol_matches(&state.secure_web, &before.secure_web)
                        || !restored_protocol_matches(&state.socks, &before.socks)
                        || before.auto_proxy != state.auto_proxy
                        || before.bypass != state.bypass
                })
            })
            .map(service_patch)
            .collect();
        let method =
            self.try_batch_logged("restore_write", started, self.try_helper_apply(&patches))?;
        if matches!(method, ProxyWrite::Networksetup(_)) {
            for state in states {
                let old =
                    current.and_then(|s| s.services.iter().find(|s| s.service == state.service));
                for (protocol, name, value, before) in [
                    (ProxyType::Http, "web", &state.web, old.map(|s| &s.web)),
                    (
                        ProxyType::Https,
                        "secure web",
                        &state.secure_web,
                        old.map(|s| &s.secure_web),
                    ),
                    (
                        ProxyType::Socks,
                        "socks",
                        &state.socks,
                        old.map(|s| &s.socks),
                    ),
                ] {
                    let result = match before {
                        Some(before) if restored_protocol_matches(value, before) => Ok(()),
                        Some(before) => {
                            self.change_protocol(protocol, &state.service, before, value)
                        }
                        None => self.set_protocol(protocol, &state.service, value),
                    };
                    if let Err(error) = result {
                        errors.push(format!("{} {name}: {error}", state.service));
                    }
                }
                let pac = match old.map(|s| &s.auto_proxy) {
                    Some(before) if before == &state.auto_proxy => Ok(()),
                    Some(before) if before.url == state.auto_proxy.url => {
                        self.set_auto_proxy_enabled(&state.service, state.auto_proxy.enabled)
                    }
                    _ => self.apply_auto_proxy(&state.service, &state.auto_proxy),
                };
                if let Err(error) = pac {
                    errors.push(format!("{} automatic proxy: {error}", state.service));
                }
                if old.is_none_or(|s| s.bypass != state.bypass)
                    && let Err(error) = self.apply_bypass(&state.service, &state.bypass)
                {
                    errors.push(format!("{} bypass domains: {error}", state.service));
                }
            }
        }
        self.log_proxy_write("restore_write", started, method, errors.is_empty());
        if !errors.is_empty() {
            return Err(platform_error(format!(
                "system proxy recovery was incomplete: {}",
                errors.join("; ")
            )));
        }
        let started = std::time::Instant::now();
        let restored = self.state(&states.iter().map(|s| s.service.clone()).collect::<Vec<_>>())?;
        for (expected, actual) in states.iter().zip(&restored.services) {
            if !restored_protocol_matches(&expected.web, &actual.web)
                || !restored_protocol_matches(&expected.secure_web, &actual.secure_web)
                || !restored_protocol_matches(&expected.socks, &actual.socks)
                || expected.auto_proxy != actual.auto_proxy
                || expected.bypass != actual.bypass
            {
                return Err(platform_error(format!(
                    "system proxy did not match the recovery snapshot for {}",
                    expected.service
                )));
            }
        }
        self.log_proxy_phase("restore_verify", started);
        Ok(restored)
    }

    // networksetup enables a manual proxy or PAC as part of setting its address.
    // sysproxy's combined setters always follow it with a second state write.
    // Keep those setters for disabled snapshots: writing the address requires
    // an explicit OFF afterwards, even when the old switch was already off.
    fn write_enabled_address(
        &mut self,
        command: &str,
        service: &str,
        args: &[&str],
    ) -> Result<(), AppError> {
        if service.starts_with('-') || service.trim().is_empty() {
            return Err(platform_error("invalid network service"));
        }
        validate_argument("network service", service)?;
        let mut argv = vec![command, service];
        argv.extend_from_slice(args);
        let output = self.runner.run(&argv).map_err(platform_io_error)?;
        if !output.status.success() {
            return Err(platform_error(format!(
                "networksetup {command} failed ({}): {}{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            )));
        }
        Ok(())
    }

    fn set_protocol(
        &mut self,
        protocol: ProxyType,
        service: &str,
        state: &ProxyProtocolState,
    ) -> Result<(), AppError> {
        if state.enabled {
            ProxyEndpoint::new(&state.endpoint.host, state.endpoint.port)?;
            let command = match protocol {
                ProxyType::Http => "-setwebproxy",
                ProxyType::Https => "-setsecurewebproxy",
                ProxyType::Socks => "-setsocksfirewallproxy",
            };
            return self.write_enabled_address(
                command,
                service,
                &[&state.endpoint.host, &state.endpoint.port.to_string()],
            );
        }
        let proxy = sysproxy::Sysproxy {
            enable: state.enabled,
            host: state.endpoint.host.clone(),
            port: state.endpoint.port,
            bypass: String::new(),
        };
        Networksetup::new(&mut self.runner)
            .set_proxy(protocol, service, &proxy)
            .map_err(platform_error)
    }

    fn apply_auto_proxy(&mut self, service: &str, state: &AutoProxyState) -> Result<(), AppError> {
        if state.enabled {
            let url = state.url.as_deref().unwrap_or_default();
            validate_argument("PAC URL", url)?;
            return self.write_enabled_address("-setautoproxyurl", service, &[url]);
        }
        let proxy = sysproxy::Autoproxy {
            enable: state.enabled,
            url: state.url.clone().unwrap_or_default(),
        };
        Networksetup::new(&mut self.runner)
            .set_auto_proxy(service, &proxy)
            .map_err(platform_error)
    }

    fn apply_bypass(&mut self, service: &str, domains: &[String]) -> Result<(), AppError> {
        for domain in domains {
            validate_argument("proxy bypass domain", domain)?;
        }
        Networksetup::new(&mut self.runner)
            .set_bypass(service, &domains.join(","))
            .map_err(platform_error)
    }
}

#[cfg(target_os = "macos")]
impl<R: sysproxy::macos::CommandRunner> SystemProxyPlatform for MacSystemProxy<R> {
    fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        MacSystemProxy::configure(self, services, target)
    }
    fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        MacSystemProxy::configure_with_snapshot(self, services, target)
    }
    fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
        self.restore_services(&state.services).map(|_| ())
    }
    fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        MacSystemProxy::state(self, services)
    }

    fn recovery_pending(&self) -> bool {
        MacSystemProxy::recovery_pending(self)
    }

    fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        MacSystemProxy::list_network_services(self)
    }

    fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        MacSystemProxy::disable(self, services)
    }

    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        MacSystemProxy::recover_pending(self)
    }
}

#[cfg(not(target_os = "macos"))]
pub struct MacSystemProxy<R> {
    _runner: R,
    inner: desktop_proxy::DesktopSystemProxy<desktop_proxy::NativeDesktopProxyBackend>,
}

#[cfg(not(target_os = "macos"))]
impl MacSystemProxy<SystemProxyRunner> {
    pub fn system(recovery_path: impl Into<PathBuf>) -> Self {
        Self {
            _runner: SystemProxyRunner,
            inner: desktop_proxy::DesktopSystemProxy::new(
                desktop_proxy::NativeDesktopProxyBackend,
                recovery_path,
            ),
        }
    }

    pub fn system_with_helper(
        recovery_path: impl Into<PathBuf>,
        _helper_socket: impl Into<PathBuf>,
    ) -> Self {
        Self::system(recovery_path)
    }

    pub(crate) fn with_log_sender(
        self,
        _tx: std::sync::mpsc::SyncSender<crate::domain::LogEvent>,
    ) -> Self {
        self
    }

    pub fn set_read_only(&mut self) {
        self.inner.set_read_only();
    }

    pub fn active_network_services(&mut self) -> Result<Vec<String>, AppError> {
        self.inner.active_network_services()
    }

    pub fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        self.inner.state(services)
    }

    pub fn recovery_pending(&self) -> bool {
        self.inner.recovery_pending()
    }

    pub fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        self.inner.list_network_services()
    }

    pub fn remap_endpoints(
        &mut self,
        services: &[String],
        old_http: &ProxyEndpoint,
        old_socks: Option<&ProxyEndpoint>,
        new: &ProxyEndpoint,
    ) -> Result<(), AppError> {
        self.inner
            .remap_endpoints(services, old_http, old_socks, new)
    }

    pub fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        self.inner.configure(services, target)
    }

    pub fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        self.inner.disable(services)
    }

    pub fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        self.inner.recover_pending()
    }
}

#[cfg(not(target_os = "macos"))]
impl SystemProxyPlatform for MacSystemProxy<SystemProxyRunner> {
    fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        self.inner.configure(services, target)
    }

    fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        self.inner.configure_with_snapshot(services, target)
    }

    fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
        self.inner.restore_snapshot(state)
    }

    fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        self.inner.state(services)
    }

    fn recovery_pending(&self) -> bool {
        self.inner.recovery_pending()
    }

    fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        self.inner.list_network_services()
    }

    fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        self.inner.disable(services)
    }

    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        self.inner.recover_pending()
    }

    fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        self.inner.recover_owned()
    }

    fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        self.inner.recover_stale_on_startup()
    }
}

fn validate_services(services: &[String]) -> Result<(), AppError> {
    if services.is_empty()
        || services
            .iter()
            .any(|service| service.trim().is_empty() || service.chars().any(char::is_control))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "at least one valid network service is required",
        ));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn write_recovery(path: &Path, state: &SystemProxyState) -> Result<(), AppError> {
    let parent = path
        .parent()
        .ok_or_else(|| platform_error("recovery path has no parent"))?;
    fs::create_dir_all(parent).map_err(storage_error)?;
    let temporary = path.with_extension("tmp");
    fs::write(
        &temporary,
        serde_json::to_vec_pretty(state).map_err(storage_error)?,
    )
    .map_err(storage_error)?;
    fs::rename(temporary, path).map_err(storage_error)
}

#[cfg(target_os = "macos")]
fn read_recovery(path: &Path) -> Result<SystemProxyState, AppError> {
    if !path.is_file() {
        return Err(AppError::new(
            ErrorCode::NotFound,
            "no pending system proxy recovery record",
        ));
    }
    let bytes = fs::read(path).map_err(storage_error)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        storage_error(crate::config::format_serde_json_error(
            "system-proxy-recovery.json",
            &error,
        ))
    })
}

#[cfg(target_os = "macos")]
fn restored_protocol_matches(expected: &ProxyProtocolState, actual: &ProxyProtocolState) -> bool {
    // An empty disabled endpoint only restores the switch. networksetup retains
    // the last saved address, so exact endpoint equality would reject a valid restore.
    expected.enabled == actual.enabled
        && ((!expected.enabled && expected.endpoint.host.is_empty() && expected.endpoint.port == 0)
            || expected.endpoint == actual.endpoint)
}

#[cfg(target_os = "macos")]
fn service_patch(state: &SystemProxyServiceState) -> SystemProxyServicePatch {
    SystemProxyServicePatch {
        service: state.service.clone(),
        web: SystemProxyProtocolPatch {
            enabled: state.web.enabled,
            host: state.web.endpoint.host.clone(),
            port: state.web.endpoint.port,
        },
        secure_web: SystemProxyProtocolPatch {
            enabled: state.secure_web.enabled,
            host: state.secure_web.endpoint.host.clone(),
            port: state.secure_web.endpoint.port,
        },
        socks: SystemProxyProtocolPatch {
            enabled: state.socks.enabled,
            host: state.socks.endpoint.host.clone(),
            port: state.socks.endpoint.port,
        },
        auto_proxy_enabled: state.auto_proxy.enabled,
        auto_proxy_url: state.auto_proxy.url.clone(),
        bypass: state.bypass.clone(),
    }
}

#[cfg(target_os = "macos")]
fn target_service_patch(
    current: &SystemProxyServiceState,
    target: &SystemProxyTarget,
) -> Option<SystemProxyServicePatch> {
    let mut next = current.clone();
    match target {
        SystemProxyTarget::Manual { endpoint, bypass } => {
            let desired = ProxyProtocolState {
                enabled: true,
                endpoint: endpoint.clone(),
            };
            next.auto_proxy.enabled = false;
            next.web = desired.clone();
            next.secure_web = desired.clone();
            next.socks = desired;
            next.bypass = bypass.clone();
        }
        SystemProxyTarget::Pac { url } => {
            next.web.enabled = false;
            next.secure_web.enabled = false;
            next.socks.enabled = false;
            next.auto_proxy = AutoProxyState {
                enabled: true,
                url: Some(url.clone()),
            };
        }
    }
    if next == *current {
        None
    } else {
        Some(service_patch(&next))
    }
}

#[cfg(target_os = "macos")]
enum ProxyWrite {
    Unchanged,
    Helper,
    Networksetup(&'static str),
}

fn remove_recovery(path: &Path) -> Result<(), AppError> {
    fs::remove_file(path).map_err(storage_error)
}

fn platform_io_error(error: io::Error) -> AppError {
    platform_error(error)
}

fn platform_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::PlatformFailed, error.to_string())
}

fn storage_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    mod proxy_performance;
    #[cfg(target_os = "macos")]
    #[test]
    fn read_only_proxy_never_writes_or_restores_copied_recovery() {
        let dir = TestDir::new();
        let recovery = dir.0.join("recovery.json");
        fs::write(&recovery, "copied production recovery").unwrap();
        let mut proxy = MacSystemProxy::new(FakeRunner::default(), &recovery);
        proxy.set_read_only();
        assert!(!proxy.recovery_pending());
        assert_eq!(
            proxy.recover_pending().unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            proxy.disable(&["Wi-Fi".into()]).unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            proxy
                .configure(
                    &["Wi-Fi".into()],
                    &SystemProxyTarget::Manual {
                        endpoint: ProxyEndpoint::new("127.0.0.1", 7890).unwrap(),
                        bypass: Vec::new(),
                    }
                )
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied
        );
        assert!(proxy.runner.calls.is_empty());
        assert_eq!(
            fs::read_to_string(recovery).unwrap(),
            "copied production recovery"
        );
    }
    use std::{
        collections::VecDeque,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    #[derive(Default)]
    struct FakeRunner {
        outputs: VecDeque<Result<String, AppError>>,
        calls: Vec<Vec<String>>,
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, program: &str, args: &[String]) -> Result<String, AppError> {
            let mut call = vec![program.to_owned()];
            call.extend_from_slice(args);
            self.calls.push(call);
            self.outputs
                .pop_front()
                .unwrap_or_else(|| Ok(String::new()))
        }
    }

    #[cfg(target_os = "macos")]
    impl sysproxy::macos::CommandRunner for FakeRunner {
        fn run(&mut self, args: &[&str]) -> std::io::Result<std::process::Output> {
            use std::os::unix::process::ExitStatusExt as _;
            let result = CommandRunner::run(
                self,
                NETWORK_SETUP,
                &args.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
            );
            let (status, stdout, stderr) = match result {
                Ok(text) => (0, text.into_bytes(), vec![]),
                Err(error) => (1 << 8, vec![], error.message.into_bytes()),
            };
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(status),
                stdout,
                stderr,
            })
        }
    }

    struct TestDir(PathBuf);

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    impl TestDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "verge-platform-{}-{nonce}-{}",
                std::process::id(),
                TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn single_instance_lock_is_exclusive_and_released_on_drop() {
        let directory = TestDir::new();
        let first = SingleInstance::acquire(&directory.0).unwrap();
        let error = SingleInstance::acquire(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        drop(first);
        SingleInstance::acquire(&directory.0).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn helper_client_distinguishes_ready_and_not_installed() {
        use std::os::unix::net::UnixListener;

        // macOS limits sockaddr_un paths to 103 bytes, even with a long TMPDIR.
        let directory = tempfile::tempdir_in("/tmp").unwrap();
        let socket = directory.path().join("helper.sock");
        assert_eq!(
            MacHelperClient::new(&socket).status(),
            HelperStatus::NotInstalled
        );
        let listener = UnixListener::bind(&socket).unwrap();
        // SAFETY: getuid has no preconditions.
        let uid = unsafe { libc::getuid() };
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let tun = verge_helper::shared_tun_backend(verge_helper::MacTun::default());
            verge_helper::serve_connection(stream, uid, &tun).unwrap();
        });
        assert_eq!(
            MacHelperClient::new(&socket).status(),
            HelperStatus::ready(PROTOCOL_VERSION)
        );
        server.join().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn helper_client_maps_tun_responses_and_errors() {
        use std::os::{
            fd::{AsFd, OwnedFd},
            unix::net::UnixListener,
        };

        struct FakeTun {
            fd: OwnedFd,
        }

        impl verge_helper::TunBackend for FakeTun {
            fn tun_lifecycle_supported(&self) -> bool {
                true
            }

            fn tun_fd_lease_supported(&self) -> bool {
                true
            }

            fn descriptor(&self, _device: &str) -> Result<OwnedFd, verge_helper::HelperFailure> {
                Ok(self.fd.as_fd().try_clone_to_owned().unwrap())
            }

            fn enable_tun(
                &mut self,
                _config: &verge_helper::ValidatedTun,
            ) -> Result<String, verge_helper::HelperFailure> {
                Ok("utun4".into())
            }

            fn activate(
                &mut self,
                _device: &str,
                _ipv6: bool,
            ) -> Result<(), verge_helper::HelperFailure> {
                Ok(())
            }

            fn release_lease(
                &mut self,
                _lease_id: u64,
                _device: &str,
            ) -> Result<(), verge_helper::HelperFailure> {
                Ok(())
            }

            fn disable_tun(
                &mut self,
                _device: Option<&str>,
            ) -> Result<(), verge_helper::HelperFailure> {
                Err(verge_helper::HelperFailure {
                    code: "tun_not_managed",
                    message: "device is not managed by this helper".into(),
                })
            }
        }

        // macOS limits sockaddr_un paths to 103 bytes, even with a long TMPDIR.
        let directory = tempfile::tempdir_in("/tmp").unwrap();
        let socket = directory.path().join("helper.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (source, _peer) = UnixStream::pair().unwrap();
        // SAFETY: getuid has no preconditions.
        let uid = unsafe { libc::getuid() };
        let server = std::thread::spawn(move || {
            let tun = verge_helper::shared_tun_backend(FakeTun { fd: source.into() });
            for stream in listener.incoming().take(4) {
                verge_helper::serve_connection(stream.unwrap(), uid, &tun).unwrap();
            }
        });
        let client = MacHelperClient::new(&socket);

        let capabilities = client.capabilities().unwrap();
        assert_eq!(capabilities.protocol_version, PROTOCOL_VERSION);
        assert!(capabilities.tun_lifecycle);
        assert!(capabilities.tun_fd_lease);

        let mut lease = TunLease::prepare(&socket, false).unwrap();
        assert_eq!(lease.device, "utun4");
        lease.activate().unwrap();
        lease.release().unwrap();

        let error = client.disable_tun(Some("utun9")).unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("not managed"));
        server.join().unwrap();
    }

    #[test]
    fn helper_tun_readiness_distinguishes_missing_and_stale_sockets() {
        let directory = TestDir::new();
        let missing = directory.0.join("m.sock");
        assert_eq!(
            MacHelperClient::new(&missing).tun_lease_readiness(),
            HelperTunReadiness::NotInstalled
        );
        let stale = directory.0.join("s.sock");
        fs::write(&stale, b"stale").unwrap();
        assert_eq!(
            MacHelperClient::new(&stale).tun_lease_readiness(),
            HelperTunReadiness::Incompatible
        );
    }

    #[test]
    fn keychain_uses_argumentized_security_commands() {
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Ok("stored-secret\n".into()));
        runner.outputs.push_back(Ok(String::new()));
        runner.outputs.push_back(Ok(String::new()));
        let mut keychain = MacKeychain::new(runner, "com.zzzgydi.verge").unwrap();
        assert_eq!(keychain.get("openai").unwrap(), "stored-secret");
        keychain.set("openai", "new-secret").unwrap();
        keychain.delete("openai").unwrap();
        assert_eq!(keychain.runner.calls.len(), 3);
        assert!(
            keychain
                .runner
                .calls
                .iter()
                .all(|call| call.first().is_some_and(|program| program == SECURITY))
        );
        assert_eq!(
            MacKeychain::new(FakeRunner::default(), "bad\nservice")
                .err()
                .unwrap()
                .code,
            ErrorCode::InvalidInput
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn local_keychain_round_trips_and_deletes_secret() {
        let mut nonce = [0_u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let account = format!("ci-test-{}", hex::encode(nonce));
        let mut keychain = MacKeychain::new(ProcessRunner, "com.zzzgydi.verge.test").unwrap();
        keychain.set(&account, "local-secret-value").unwrap();
        assert_eq!(keychain.get(&account).unwrap(), "local-secret-value");
        keychain.delete(&account).unwrap();
        assert_eq!(
            keychain.get(&account).unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn non_macos_recover_pending_reports_not_found_when_record_missing() {
        let dir = TestDir::new();
        let recovery = dir.0.join("recovery.json");
        let mut proxy = MacSystemProxy::system(&recovery);
        assert!(!proxy.recovery_pending());
        assert_eq!(
            proxy.recover_pending().unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn notifications_pass_dynamic_text_as_argv() {
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Ok(String::new()));
        let mut notifier = MacNotifier::new(runner);
        #[cfg(target_os = "macos")]
        {
            notifier.notify("Verge", "Diagnostics exported").unwrap();
            let call = &notifier.runner.calls[0];
            assert_eq!(call[0], OSASCRIPT);
            assert_eq!(&call[4..], ["Verge", "Diagnostics exported"]);
        }
        #[cfg(target_os = "linux")]
        {
            notifier.notify("Verge", "Diagnostics exported").unwrap();
            let call = &notifier.runner.calls[0];
            assert_eq!(call[0], "notify-send");
            assert_eq!(&call[4..], ["Verge", "Diagnostics exported"]);
        }
        assert_eq!(
            notifier.notify("Verge", "bad\nbody").unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[derive(Default)]
    struct FakeLoginItem {
        mode: LoginMode,
        calls: Vec<&'static str>,
        failure: Option<AppError>,
    }

    impl LoginItemService for FakeLoginItem {
        fn status(&mut self) -> Result<LoginMode, AppError> {
            self.calls.push("status");
            match &self.failure {
                Some(error) => Err(error.clone()),
                None => Ok(self.mode),
            }
        }

        fn set_mode(&mut self, mode: LoginMode) -> Result<(), AppError> {
            self.calls
                .push(if mode.enabled() { "enable" } else { "disable" });
            match self.failure.take() {
                Some(error) => Err(error),
                None => {
                    self.mode = mode;
                    Ok(())
                }
            }
        }
    }

    #[test]
    fn login_item_service_fake_records_sequence_and_maps_errors() {
        let mut item = FakeLoginItem::default();
        assert_eq!(item.status().unwrap(), LoginMode::Disabled);
        item.set_mode(LoginMode::Window).unwrap();
        assert_eq!(item.status().unwrap(), LoginMode::Window);
        item.set_mode(LoginMode::Disabled).unwrap();
        assert_eq!(item.calls, ["status", "enable", "status", "disable"]);

        item.failure = Some(AppError::new(
            ErrorCode::PlatformFailed,
            "not a bundled .app",
        ));
        let error = item.set_mode(LoginMode::Window).unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("not a bundled .app"));
        assert_eq!(item.status().unwrap(), LoginMode::Disabled);
    }

    #[test]
    fn default_login_item_service_is_constructible() {
        let mut service = default_login_item_service();
        // 只验证对象可构造；真实系统交互留待人工冒烟。
        let _ = &mut service;
    }

    #[cfg(target_os = "macos")]
    fn output(enabled: bool, host: &str, port: u16) -> String {
        format!(
            "Enabled: {}\nServer: {host}\nPort: {port}\nAuthenticated Proxy Enabled: 0\n",
            if enabled { "Yes" } else { "No" }
        )
    }

    #[cfg(target_os = "macos")]
    fn snapshot_outputs(runner: &mut FakeRunner, services: usize) {
        for index in 0..services {
            runner
                .outputs
                .push_back(Ok(output(false, "old.local", 8080)));
            runner
                .outputs
                .push_back(Ok(output(true, "secure.local", 8443)));
            runner
                .outputs
                .push_back(Ok(output(false, "socks.local", 1080)));
            runner
                .outputs
                .push_back(Ok("URL: (null)\nEnabled: No\n".into()));
            runner.outputs.push_back(Ok(format!(
                "There aren't any bypass domains set on {}.\n",
                if index == 0 { "Wi-Fi" } else { "Ethernet" }
            )));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn disabled_unconfigured_proxy_is_readable_and_restores_without_endpoint() {
        let directory = TestDir::new();
        let mut runner = FakeRunner::default();
        runner
            .outputs
            .push_back(Ok("Enabled: No\nServer: \nPort: \n".into()));
        runner.outputs.push_back(Ok(output(true, "", 0)));
        let mut proxy = MacSystemProxy::new(runner, directory.0.join("recovery.json"));
        let state = proxy.get_protocol(ProxyType::Http, "Wi-Fi").unwrap();
        assert!(!state.enabled);
        assert_eq!(state.endpoint.port, 0);
        assert!(state.endpoint.host.is_empty());
        assert!(proxy.get_protocol(ProxyType::Http, "Wi-Fi").is_err());
        proxy.runner.calls.clear();
        proxy
            .set_protocol(ProxyType::Http, "Wi-Fi", &state)
            .unwrap();
        assert_eq!(
            proxy.runner.calls,
            vec![vec![NETWORK_SETUP, "-setwebproxystate", "Wi-Fi", "off"]]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn invalid_proxy_snapshot_prevents_mutation_and_recovery_record() {
        for (index, invalid) in [
            (0, "Enabled: No\nServer: host\nPort: 0\n"),
            (1, "Enabled: No\nServer: \nPort: 8080\n"),
            (2, "Enabled: No\nServer: bad\thost\nPort: 1080\n"),
            (3, "URL: http://bad\turl/proxy.pac\nEnabled: No\n"),
            (4, "localhost\nEmpty\n"),
        ] {
            let directory = TestDir::new();
            let recovery = directory.0.join("recovery.json");
            let mut runner = FakeRunner::default();
            snapshot_outputs(&mut runner, 1);
            runner.outputs[index] = Ok(invalid.into());
            let mut proxy = MacSystemProxy::new(runner, &recovery);
            let error = proxy
                .configure(
                    &["Wi-Fi".into()],
                    &SystemProxyTarget::Manual {
                        endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                        bypass: Vec::new(),
                    },
                )
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::PlatformFailed);
            assert!(!recovery.exists());
            assert!(
                proxy
                    .runner
                    .calls
                    .iter()
                    .all(|call| call[1].starts_with("-get"))
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_multiple_services_without_shell_commands() {
        let directory = TestDir::new();
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 2);
        let mut proxy = MacSystemProxy::new(runner, directory.0.join("recovery.json"));
        let state = proxy.state(&["Wi-Fi".into(), "Ethernet".into()]).unwrap();
        assert_eq!(state.services.len(), 2);
        assert_eq!(proxy.runner.calls[0][0], NETWORK_SETUP);
        assert_eq!(proxy.runner.calls[0][2], "Wi-Fi");
        assert!(!state.recovery_pending);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn discovers_enabled_network_services_and_skips_disabled_entries() {
        let directory = TestDir::new();
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Ok(
            "An asterisk (*) denotes that a network service is disabled.\nWi-Fi\n*Ethernet\nUSB 10/100/1000 LAN\n"
                .into(),
        ));
        let mut proxy = MacSystemProxy::new(runner, directory.0.join("recovery.json"));
        assert_eq!(
            proxy.list_network_services().unwrap(),
            ["Wi-Fi", "USB 10/100/1000 LAN"]
        );
        assert_eq!(
            proxy.runner.calls[0],
            [NETWORK_SETUP, "-listallnetworkservices"]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn network_port_remap_preserves_unrelated_protocols_and_recovery_record() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        fs::write(&recovery, "original-recovery-record").unwrap();
        let mut runner = FakeRunner::default();
        for _ in 0..2 {
            runner.outputs.extend([
                Ok(output(true, "127.0.0.1", 7890)),
                Ok(output(true, "unrelated.local", 8443)),
                Ok(output(false, "127.0.0.1", 7890)),
                Ok("URL: (null)\nEnabled: No\n".into()),
                Ok("There aren't any bypass domains set on Wi-Fi.\n".into()),
            ]);
        }
        runner.outputs.push_back(Ok(String::new()));
        snapshot_outputs(&mut runner, 1);
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        let old = ProxyEndpoint::new("127.0.0.1", 7890).unwrap();
        let new = ProxyEndpoint::new("127.0.0.1", 9000).unwrap();
        proxy
            .remap_endpoints(&["Wi-Fi".into()], &old, Some(&old), &new)
            .unwrap();
        let writes = proxy
            .runner
            .calls
            .iter()
            .filter(|call| call.get(1).is_some_and(|arg| arg.starts_with("-set")))
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0][1], "-setwebproxy");
        assert_eq!(writes[0].last().unwrap(), "9000");
        assert_eq!(
            fs::read_to_string(recovery).unwrap(),
            "original-recovery-record"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn disable_external_proxy_without_recovery_clears_all_protocols() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 1);
        runner.outputs.push_back(Ok(String::new()));
        snapshot_outputs(&mut runner, 1);
        runner.outputs[7] = Ok(output(false, "secure.local", 8443));
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        proxy.disable(&["Wi-Fi".into()]).unwrap();
        assert!(!recovery.exists());
        let writes = proxy
            .runner
            .calls
            .iter()
            .filter(|call| call[1].starts_with("-set"))
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 1);
        assert_eq!(proxy.runner.calls.len(), 11);
        assert_eq!(
            writes[0],
            &[NETWORK_SETUP, "-setsecurewebproxystate", "Wi-Fi", "off"]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_recovery_keeps_record_for_next_start() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let previous = SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: ProxyProtocolState {
                    enabled: false,
                    endpoint: ProxyEndpoint::new("old.local", 8080).unwrap(),
                },
                secure_web: ProxyProtocolState {
                    enabled: false,
                    endpoint: ProxyEndpoint::new("old.local", 8080).unwrap(),
                },
                socks: ProxyProtocolState {
                    enabled: false,
                    endpoint: ProxyEndpoint::new("old.local", 1080).unwrap(),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: Vec::new(),
            }],
            recovery_pending: false,
        };
        write_recovery(&recovery, &previous).unwrap();
        let mut runner = FakeRunner::default();
        runner
            .outputs
            .push_back(Err(platform_error("permission denied")));
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        assert!(proxy.recover_pending().is_err());
        assert!(recovery.is_file());
        assert_eq!(proxy.runner.calls.len(), 8);
    }

    #[cfg(target_os = "macos")]
    fn recovery_fixture() -> SystemProxyState {
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 1);
        let directory = TestDir::new();
        MacSystemProxy::new(runner, directory.0.join("recovery.json"))
            .state(&["Wi-Fi".into()])
            .unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recovery_read_failure_retains_record_and_can_retry() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        write_recovery(&recovery, &recovery_fixture()).unwrap();
        let original = fs::read(&recovery).unwrap();
        let mut runner = FakeRunner::default();
        runner.outputs.extend((0..8).map(|_| Ok(String::new())));
        runner.outputs.push_back(Err(platform_error("read failed")));
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        assert!(
            proxy
                .recover_pending()
                .unwrap_err()
                .message
                .contains("read failed")
        );
        assert_eq!(fs::read(&recovery).unwrap(), original);
        proxy
            .runner
            .outputs
            .extend((0..8).map(|_| Ok(String::new())));
        snapshot_outputs(&mut proxy.runner, 1);
        let restored = proxy.recover_pending().unwrap();
        assert_eq!(restored, recovery_fixture());
        assert!(!recovery.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recovery_mismatch_retains_record_for_all_proxy_fields() {
        for (index, actual) in [
            (0, output(true, "old.local", 8080)),
            (0, output(false, "wrong.local", 8080)),
            (1, output(false, "secure.local", 8443)),
            (2, output(true, "socks.local", 1080)),
            (3, "URL: http://wrong.local/proxy.pac\nEnabled: No\n".into()),
            (
                3,
                "URL: http://wrong.local/proxy.pac\nEnabled: Yes\n".into(),
            ),
            (4, "wrong.local\n".into()),
        ] {
            let directory = TestDir::new();
            let recovery = directory.0.join("recovery.json");
            write_recovery(&recovery, &recovery_fixture()).unwrap();
            let original = fs::read(&recovery).unwrap();
            let mut runner = FakeRunner::default();
            // Normal disable tries a fresh snapshot before falling back to recovery.
            runner
                .outputs
                .push_back(Err(platform_error("initial read unavailable")));
            runner.outputs.extend((0..8).map(|_| Ok(String::new())));
            snapshot_outputs(&mut runner, 1);
            runner.outputs[9 + index] = Ok(actual);
            let mut proxy = MacSystemProxy::new(runner, &recovery);
            let error = proxy.disable(&["Wi-Fi".into()]).unwrap_err();
            assert!(error.message.contains("did not match"));
            assert_eq!(fs::read(&recovery).unwrap(), original);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recovery_of_empty_disabled_endpoint_allows_saved_values() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let mut saved = recovery_fixture();
        saved.services[0].web.endpoint = ProxyEndpoint {
            host: String::new(),
            port: 0,
        };
        write_recovery(&recovery, &saved).unwrap();
        let mut runner = FakeRunner::default();
        runner.outputs.extend((0..7).map(|_| Ok(String::new())));
        snapshot_outputs(&mut runner, 1);
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        let restored = proxy.recover_pending().unwrap();
        assert_eq!(restored.services[0].web.endpoint.host, "old.local");
        assert!(!recovery.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn recovery_rejects_invalid_enabled_endpoints() {
        for (host, port) in [("old.local", 0), ("", 8080)] {
            let directory = TestDir::new();
            let recovery = directory.0.join("recovery.json");
            let mut saved = recovery_fixture();
            saved.services[0].web = ProxyProtocolState {
                enabled: true,
                endpoint: ProxyEndpoint {
                    host: host.into(),
                    port,
                },
            };
            write_recovery(&recovery, &saved).unwrap();
            let mut proxy = MacSystemProxy::new(FakeRunner::default(), &recovery);
            assert!(proxy.recover_pending().is_err());
            assert!(recovery.exists());
            assert!(
                !proxy
                    .runner
                    .calls
                    .iter()
                    .any(|call| { call[1] == "-setwebproxy" || call[1] == "-setwebproxystate" })
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn snapshot_reads_socks_pac_and_bypass() {
        let directory = TestDir::new();
        let mut runner = FakeRunner::default();
        runner
            .outputs
            .push_back(Ok(output(false, "old.local", 8080)));
        runner
            .outputs
            .push_back(Ok(output(true, "secure.local", 8443)));
        runner
            .outputs
            .push_back(Ok(output(true, "socks.local", 1080)));
        runner
            .outputs
            .push_back(Ok("URL: http://127.0.0.1/proxy.pac\nEnabled: Yes\n".into()));
        runner
            .outputs
            .push_back(Ok("*.local\n192.168.0.0/16\n".into()));
        let mut proxy = MacSystemProxy::new(runner, directory.0.join("recovery.json"));
        let state = proxy.state(&["Wi-Fi".into()]).unwrap();
        let service = &state.services[0];
        assert_eq!(
            service.socks.endpoint,
            ProxyEndpoint::new("socks.local", 1080).unwrap()
        );
        assert!(service.socks.enabled);
        assert_eq!(
            service.auto_proxy.url.as_deref(),
            Some("http://127.0.0.1/proxy.pac")
        );
        assert!(service.auto_proxy.enabled);
        assert_eq!(service.bypass, ["*.local", "192.168.0.0/16"]);
        let calls = &proxy.runner.calls;
        assert_eq!(calls[2][1], "-getsocksfirewallproxy");
        assert_eq!(calls[3][1], "-getautoproxyurl");
        assert_eq!(calls[4][1], "-getproxybypassdomains");
    }

    #[cfg(target_os = "macos")]
    fn unified_outputs(runner: &mut FakeRunner, pac: bool) {
        for _ in 0..3 {
            runner
                .outputs
                .push_back(Ok(output(!pac, "127.0.0.1", 7897)));
        }
        runner.outputs.push_back(Ok(if pac {
            "URL: http://127.0.0.1:1234/proxy.pac\nEnabled: Yes\n"
        } else {
            "URL: (null)\nEnabled: No\n"
        }
        .into()));
        runner.outputs.push_back(Ok("localhost\n*.local\n".into()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unified_proxy_switches_modes_and_preserves_original_recovery() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 1);
        runner.outputs.extend((0..4).map(|_| Ok(String::new())));
        unified_outputs(&mut runner, false);
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        let services = ["Wi-Fi".into()];
        let manual = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "*.local".into()],
        };
        let state = proxy.configure(&services, &manual).unwrap();
        assert!(manual.matches(&state));
        assert!(state.recovery_pending);
        assert_eq!(
            crate::optimization::proxy_severity(&Ok(state.clone()), Some(&manual)),
            crate::optimization::Severity::Pass
        );
        assert_eq!(
            crate::optimization::proxy_severity(&Ok(state), None),
            crate::optimization::Severity::Warning
        );
        let original = fs::read(&recovery).unwrap();
        let writes: Vec<_> = proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[1].starts_with("-set"))
            .collect();
        assert_eq!(writes.len(), 4);
        assert_eq!(writes[0][1], "-setwebproxy");
        for (index, command) in [
            (0, "-setwebproxy"),
            (1, "-setsecurewebproxy"),
            (2, "-setsocksfirewallproxy"),
        ] {
            assert_eq!(writes[index][1], command);
            assert_eq!(&writes[index][3..], &["127.0.0.1", "7897"]);
        }
        unified_outputs(&mut proxy.runner, false);
        proxy
            .runner
            .outputs
            .extend((0..4).map(|_| Ok(String::new())));
        unified_outputs(&mut proxy.runner, true);
        let pac = SystemProxyTarget::Pac {
            url: "http://127.0.0.1:1234/proxy.pac".into(),
        };
        let state = proxy.configure(&services, &pac).unwrap();
        assert!(pac.matches(&state));
        assert!(state.recovery_pending);
        assert_eq!(
            crate::optimization::proxy_severity(&Ok(state.clone()), Some(&pac)),
            crate::optimization::Severity::Pass
        );
        assert_eq!(
            crate::optimization::proxy_severity(&Ok(state), Some(&manual)),
            crate::optimization::Severity::Warning
        );
        assert_eq!(fs::read(&recovery).unwrap(), original);
        let writes: Vec<_> = proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[1].starts_with("-set"))
            .collect();
        assert_eq!(writes[4][1], "-setwebproxystate");
        assert_eq!(writes[6][1], "-setsocksfirewallproxystate");
        assert_eq!(writes[7][1], "-setautoproxyurl");
        assert_eq!(writes.len(), 8);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unified_proxy_rolls_back_when_successful_commands_do_not_change_state() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 1);
        runner.outputs.extend((0..3).map(|_| Ok(String::new())));
        snapshot_outputs(&mut runner, 1);
        runner.outputs.extend((0..8).map(|_| Ok(String::new())));
        snapshot_outputs(&mut runner, 1);
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        let error = proxy
            .configure(
                &["Wi-Fi".into()],
                &SystemProxyTarget::Manual {
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                    bypass: vec![],
                },
            )
            .unwrap_err();
        assert!(error.message.contains("did not match"));
        assert!(!recovery.exists());
        assert!(
            proxy.runner.calls.len() > 18,
            "rollback must restore the snapshot"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unified_failure_on_second_service_restores_every_protocol() {
        let directory = TestDir::new();
        let recovery = directory.0.join("recovery.json");
        let mut runner = FakeRunner::default();
        snapshot_outputs(&mut runner, 2);
        runner.outputs.extend((0..3).map(|_| Ok(String::new())));
        runner
            .outputs
            .push_back(Err(platform_error("permission denied")));
        runner.outputs.extend((0..16).map(|_| Ok(String::new())));
        snapshot_outputs(&mut runner, 2);
        let mut proxy = MacSystemProxy::new(runner, &recovery);
        let error = proxy
            .configure(
                &["Wi-Fi".into(), "Ethernet".into()],
                &SystemProxyTarget::Manual {
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                    bypass: vec![],
                },
            )
            .unwrap_err();
        assert!(error.message.contains("permission denied"));
        assert!(!recovery.exists());
        for service in ["Wi-Fi", "Ethernet"] {
            for command in [
                "-setwebproxy",
                "-setsecurewebproxy",
                "-setsocksfirewallproxy",
                "-setautoproxystate",
                "-setproxybypassdomains",
            ] {
                assert!(
                    proxy
                        .runner
                        .calls
                        .iter()
                        .skip(14)
                        .any(|call| call[1] == command && call[2] == service)
                );
            }
        }
    }
}
