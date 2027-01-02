//! 守护进程与 GUI 进程之间的消息协议。
//!
//! 复用 `ui` 模块的 `UiRequestEnvelope` / `UiResponseEnvelope`：请求与响应语义与
//! 单进程时代完全一致，IPC 只换传输层。新增的消息只负责连接生命周期（握手、
//! 订阅、窗口激活、重复实例）与批量实时事件转发。

use crate::domain::{
    ApplicationSettingsSnapshot, ClosedConnectionEntry, DesktopCapabilities, GlobalHotkeyStatus,
    IpProviderSettings, LogEvent, NetworkTestSite, Profile, ProfileId, RealtimeEvent,
    RuntimeSettings, StartupConfigQuarantineNotice, TrafficEvent, TunFailureAlert,
};
use crate::ui::{UiRequestEnvelope, UiResponseEnvelope};
use serde::{Deserialize, Serialize};

/// Wire compatibility generation, not an application version or feature counter.
/// Keep this unchanged for internal/UI changes, optional fields with safe defaults, and
/// new error codes (readers fall back to ErrorCode::Unknown and retain the message).
/// Increment only for incompatible required fields, message shapes, or command semantics.
/// Generation 13 adopts the v0.2.0 three-top-level storage layout (`config/`, `profiles/`,
/// `runtime/`), `pipeline.yaml` v1, `TransferFile` v3, and promotes profile pipelines,
/// pipeline toggles, and offline MitM rules to baseline v13 semantics.
/// Generation 12 separates update checks from installs bound to a confirmed version.
/// Generation 11 adds Tailscale to strict CoreNetworkSettings readers and GUI probes.
/// Generation 10 removes built-in AI IPC variants and optimization model_analysis fields.
/// See README.md in this module for the evolution rules and compatibility tests.
pub const PROTOCOL_VERSION: u32 = 13;

pub const MERGE_PREVIEW: &str = "merge_preview";
pub const PROFILE_ORDER: &str = "profile_order";
pub const GEO_DATA_IMPORT: &str = "geo_data_import";
pub const GEO_DATA_UPDATE: &str = "geo_data_update";
pub const CLOSE_ALL_CONNECTIONS: &str = "close_all_connections";
pub const PIN_ROUTE: &str = "pin_route";
pub const AUTOMATION_V1: &str = "automation_v1";
pub const CLI_MCP_V1: &str = "cli_mcp_v1";
pub const MCP_HTTP_V1: &str = "mcp_http_v1";
pub const TAP_MITM_V1: &str = "tap_mitm_v1";
pub const TUN_STARTUP: &str = "tun_startup";
pub const TUN_RECOVERY_V1: &str = "tun_recovery_v1";
pub const DNS_INSPECT_V1: &str = "dns_inspect_v1";

#[cfg(test)]
mod compatibility_tests;

/// GUI → Daemon 的消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DaemonMessage {
    /// 连接建立后的第一帧必须是 Hello。
    Hello {
        protocol_version: u32,
        app_version: String,
        maintenance: bool,
        channel: String,
        #[serde(default)]
        agent: bool,
        /// Opt in to the new event variant without changing the generation-13 wire format.
        #[serde(default)]
        hotkey_events: bool,
        /// Opt in to `RealtimeEvent::NetworkChanged` without changing the generation-13 wire format.
        #[serde(default)]
        network_events: bool,
    },
    /// 常规请求，语义与单进程时代 `UiRequestEnvelope` 完全一致。
    /// 实时订阅复用 `RuntimeCommand::StartRealtime` / `StopRealtime`，
    /// 守护进程在处理它们时同步维护按连接的订阅表。
    Request(Box<UiRequestEnvelope>),
}

/// Daemon → GUI 的消息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMessage {
    /// 握手成功；`initial` 是一次拉全的领域状态快照，GUI 用于首帧渲染。
    Welcome {
        protocol_version: u32,
        initial: Box<InitialSnapshot>,
    },
    /// 请求响应，语义与单进程时代 `UiResponseEnvelope` 完全一致。
    Response(Box<UiResponseEnvelope>),
    /// 聚合后的实时事件批量（100ms 一帧），避免逐条推送撑爆 socket。
    RealtimeBatch(Vec<RealtimeEvent>),
    /// 唤醒已有窗口（守护进程要求 GUI 显示/激活主窗口）。
    ActivateWindow,
    /// 隐藏主窗口。
    HideWindow,
    /// 已有 GUI 主实例在运行，本实例应退出（守护进程随后会发 ActivateWindow 给旧实例）。
    Duplicate,
    /// 服务端主动关闭连接（版本不匹配等），GUI 应提示后退出。
    Closed { reason: String },
}

/// 连接握手成功后一次拉全的领域状态快照。
///
/// 只包含可重建的领域态；会话态（导航、表单草稿、抽屉内容）由 GUI 进程持有，
/// 每次拉起允许丢失。核心状态与实时数据仍由后续请求与订阅增量补齐。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitialSnapshot {
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub profiles: Vec<Profile>,
    pub selected_profile: Option<ProfileId>,
    pub application_settings: ApplicationSettingsSnapshot,
    pub runtime_settings: Option<RuntimeSettings>,
    #[serde(default)]
    pub mihomo_version: Option<String>,
    #[serde(default)]
    pub global_script_enabled: Option<bool>,
    #[serde(default)]
    pub active_profile_script_enabled: Option<bool>,
    #[serde(default)]
    pub global_merge_enabled: Option<bool>,
    #[serde(default)]
    pub active_profile_merge_enabled: Option<bool>,
    #[serde(default)]
    pub profile_merges_enabled: Option<Vec<ProfileId>>,
    #[serde(default)]
    pub traffic_history: Vec<TrafficEvent>,
    #[serde(default)]
    pub traffic_peak_up: u64,
    #[serde(default)]
    pub traffic_peak_down: u64,
    #[serde(default)]
    pub traffic_total_up: u64,
    #[serde(default)]
    pub traffic_total_down: u64,
    #[serde(default)]
    pub closed_connections: Vec<ClosedConnectionEntry>,
    #[serde(default)]
    pub recent_logs: Vec<LogEvent>,
    #[serde(default)]
    pub tun_failure_alert: Option<TunFailureAlert>,
    #[serde(default)]
    pub startup_config_quarantine: Option<StartupConfigQuarantineNotice>,
    #[serde(default)]
    pub desktop_capabilities: DesktopCapabilities,
    #[serde(default)]
    pub global_hotkey_status: GlobalHotkeyStatus,
    #[serde(default)]
    pub network_test_sites: Vec<NetworkTestSite>,
    #[serde(default)]
    pub ip_provider_settings: IpProviderSettings,
}

impl Default for InitialSnapshot {
    fn default() -> Self {
        Self {
            capabilities: Vec::new(),
            profiles: Vec::new(),
            selected_profile: None,
            application_settings: ApplicationSettingsSnapshot {
                settings: Default::default(),
                data_directory: String::new(),
                app_version: None,
                network_scene_status: Default::default(),
            },
            runtime_settings: None,
            mihomo_version: None,
            global_script_enabled: None,
            active_profile_script_enabled: None,
            global_merge_enabled: None,
            active_profile_merge_enabled: None,
            profile_merges_enabled: None,
            traffic_history: Vec::new(),
            traffic_peak_up: 0,
            traffic_peak_down: 0,
            traffic_total_up: 0,
            traffic_total_down: 0,
            closed_connections: Vec::new(),
            recent_logs: Vec::new(),
            tun_failure_alert: None,
            startup_config_quarantine: None,
            desktop_capabilities: DesktopCapabilities::default(),
            global_hotkey_status: GlobalHotkeyStatus::default(),
            network_test_sites: Vec::new(),
            ip_provider_settings: IpProviderSettings::default(),
        }
    }
}

impl InitialSnapshot {
    /// 快照是否为空（守护进程尚未就绪时可能为空，GUI 据此决定是否走全量刷新）。
    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
            && self.selected_profile.is_none()
            && self.runtime_settings.is_none()
    }
}

#[cfg(test)]
mod recent_logs_compat_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn initial_snapshot_deserializes_without_recent_logs_and_preserves_when_present() {
        let legacy = json!({
            "capabilities": [],
            "profiles": [],
            "selected_profile": null,
            "application_settings": {
                "settings": {},
                "data_directory": "/tmp/verge"
            },
            "runtime_settings": null
        });
        let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy).unwrap();
        assert!(decoded_legacy.recent_logs.is_empty());

        let with_logs = json!({
            "capabilities": [],
            "profiles": [],
            "selected_profile": null,
            "application_settings": {
                "settings": {},
                "data_directory": "/tmp/verge"
            },
            "runtime_settings": null,
            "recent_logs": [
                { "type": "info", "payload": "[TCP] example.com --> HK-01" },
                { "type": "warning", "payload": "slow dns lookup" }
            ]
        });
        let decoded: InitialSnapshot = serde_json::from_value(with_logs).unwrap();
        assert_eq!(decoded.recent_logs.len(), 2);
        assert_eq!(decoded.recent_logs[0].level, "info");
        assert_eq!(
            decoded.recent_logs[0].payload,
            "[TCP] example.com --> HK-01"
        );
        assert_eq!(decoded.recent_logs[1].level, "warning");
    }
}
