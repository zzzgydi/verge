use std::collections::{BTreeMap, HashSet};

use crate::domain::{AppError, ErrorCode};
use serde::{Deserialize, Deserializer, Serialize};

pub const TAP_PROXY_NAME: &str = "Verge-Tap";
pub const TAP_RETURN_LISTENER_NAME: &str = "verge-tap-return";
pub const TAP_LOCAL_HOST: &str = "tap.local";

pub const TAP_STORAGE_MIN_MB: u32 = 16;
pub const TAP_STORAGE_MAX_MB: u32 = 10_240;
pub const TAP_STORAGE_DEFAULT_MB: u32 = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapScopeMode {
    #[default]
    Targeted,
    AllHttp,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapUpstreamMode {
    #[default]
    MihomoLoopback,
    Direct,
}

fn default_clear_on_start() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapCaptureConfig {
    pub scope_mode: TapScopeMode,
    pub upstream_mode: TapUpstreamMode,
    pub domains: Vec<String>,
    pub processes: Vec<String>,
    pub bypass_hosts: Vec<String>,
    pub block_quic: bool,
    #[serde(default = "default_clear_on_start")]
    pub clear_on_start: bool,
    pub storage_mb: u32,
}

impl Default for TapCaptureConfig {
    fn default() -> Self {
        Self {
            scope_mode: TapScopeMode::Targeted,
            upstream_mode: TapUpstreamMode::MihomoLoopback,
            domains: Vec::new(),
            processes: Vec::new(),
            bypass_hosts: Vec::new(),
            block_quic: true,
            clear_on_start: default_clear_on_start(),
            storage_mb: TAP_STORAGE_DEFAULT_MB,
        }
    }
}

impl TapCaptureConfig {
    pub fn normalized(&self) -> Self {
        Self {
            scope_mode: self.scope_mode,
            upstream_mode: self.upstream_mode,
            domains: normalize_entries(&self.domains),
            processes: normalize_entries(&self.processes),
            bypass_hosts: normalize_entries(&self.bypass_hosts),
            block_quic: self.block_quic,
            clear_on_start: self.clear_on_start,
            storage_mb: self.storage_mb,
        }
    }

    pub fn validate(&self) -> Result<(), AppError> {
        if !(TAP_STORAGE_MIN_MB..=TAP_STORAGE_MAX_MB).contains(&self.storage_mb) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "tap storage_mb must be between {TAP_STORAGE_MIN_MB} and {TAP_STORAGE_MAX_MB}"
                ),
            ));
        }
        for entry in &self.domains {
            validate_host_entry(entry, "domain")?;
        }
        for entry in &self.processes {
            validate_rule_token(entry, "process")?;
        }
        for entry in &self.bypass_hosts {
            validate_host_entry(entry, "bypass_host")?;
        }
        Ok(())
    }
}

fn normalize_entries(entries: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            normalized.push(trimmed.to_owned());
        }
    }
    normalized
}

fn validate_rule_token(raw: &str, kind: &str) -> Result<(), AppError> {
    if raw
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, ',' | '(' | ')'))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid {kind} entry: contains disallowed Mihomo rule characters"),
        ));
    }
    Ok(())
}

fn validate_host_entry(raw: &str, kind: &str) -> Result<(), AppError> {
    validate_rule_token(raw, kind)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid {kind} entry {trimmed:?}: whitespace is not allowed"),
        ));
    }
    let core = trimmed
        .strip_prefix("*.")
        .or_else(|| trimmed.strip_prefix('.'))
        .unwrap_or(trimmed);
    if core.is_empty()
        || core.starts_with('.')
        || core.ends_with('.')
        || core.contains("..")
        || core.contains('*')
        || core.contains('/')
        || core.contains(':')
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid {kind} entry {trimmed:?}"),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TapRuntimeInjection {
    /// Temporary captures require a match in every requested dimension.
    pub diagnostic_intersection: bool,
    pub tap_proxy_port: u16,
    pub return_port: u16,
    pub config: TapCaptureConfig,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapLogEntry {
    pub level: String,
    pub payload: String,
}

impl From<TapLogEntry> for crate::domain::LogEvent {
    fn from(entry: TapLogEntry) -> Self {
        Self {
            source: crate::domain::LogSource::Tap,
            level: entry.level,
            payload: entry.payload,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TapDiagnosticsCapability {
    /// Capability has not yet been observed from a live `verge-tapd` `/api/status` response.
    #[default]
    Unknown,
    /// Observed `status.diagnostics == true`: supports on-demand diagnostics,
    /// sanitized section pagination, and event waiting.
    Supported,
    /// Observed `status.diagnostics == false`: legacy binary without on-demand
    /// diagnostics, sanitized section pagination, or event waiting.
    Legacy,
}

impl TapDiagnosticsCapability {
    pub const fn from_status_flag(diagnostics: bool) -> Self {
        if diagnostics {
            Self::Supported
        } else {
            Self::Legacy
        }
    }

    pub const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }

    pub const fn is_legacy(self) -> bool {
        matches!(self, Self::Legacy)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapSessionStatus {
    /// Editors always use config. Live views can show an isolated scope without saving it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temporary_config: Option<Box<TapCaptureConfig>>,
    pub instance_id: Option<String>,
    pub diagnosis: Option<TapDiagnosisStatus>,
    pub running: bool,
    pub paused: bool,
    pub binary_available: bool,
    pub binary_path: Option<String>,
    pub proxy_addr: Option<String>,
    pub api_addr: Option<String>,
    pub return_port: Option<u16>,
    pub ui_token: Option<String>,
    pub ca_cert_path: Option<String>,
    pub ca_trusted: Option<bool>,
    pub cert_download_url: Option<String>,
    pub version: Option<String>,
    pub diagnostics_capability: TapDiagnosticsCapability,
    pub pid: Option<u32>,
    pub last_error: Option<String>,
    pub config: TapCaptureConfig,
}

impl TapSessionStatus {
    pub fn active_config(&self) -> &TapCaptureConfig {
        self.temporary_config.as_deref().unwrap_or(&self.config)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapCoreUpdateStatus {
    Updated,
    #[default]
    AlreadyUpToDate,
    NoReleasePublished,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapCoreUpdateResult {
    pub status: TapCoreUpdateStatus,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub binary_path: Option<String>,
    pub message: Option<String>,
    pub session: Option<Box<TapSessionStatus>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TapCommand {
    TakeOver { instance_id: String },
    StopInstance { instance_id: String },
    GetStatus,
    GetLogs,
    ClearLogs,
    GetRules,
    UpdateRules { ruleset: TapRuleset },
    Start { config: TapCaptureConfig },
    Stop,
    SetPaused { paused: bool },
    UpdateConfig { config: TapCaptureConfig },
    InstallCaCert,
    ExportCaCert { destination: String },
    UpdateCore { version: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TapCommandOutput {
    Status(Box<TapSessionStatus>),
    Logs(Vec<TapLogEntry>),
    Rules(TapRuleset),
    Exported { path: String },
    CoreUpdate(TapCoreUpdateResult),
    NavigateMitm,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapReadyMessage {
    pub r#type: String,
    pub version: String,
    pub pid: u32,
    pub proxy_addr: String,
    pub api_addr: String,
    pub ca_cert_path: String,
    pub ui_token: String,
    pub mcp_token: String,
    pub upstream: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapStatusResponse {
    pub temporary_capture: bool,
    pub diagnostics: bool,
    pub running: bool,
    pub paused: bool,
    pub capture_count: i64,
    pub commit_seq: i64,
    pub dropped_flows: i64,
    pub storage_errors: i64,
    pub cert_download_url: String,
    pub proxy_addr: String,
    pub api_addr: String,
    pub ca_cert_path: String,
    pub upstream: String,
    pub upstream_kind: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapRuleHit {
    pub group: String,
    pub action: String,
    pub line: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TapTiming {
    pub transport_mode: Option<String>,
    pub proxy_scheme: Option<String>,
    pub connection_reused: Option<bool>,
    pub proxy_connect_used: Option<bool>,
    pub proxy_connect_status: Option<i64>,
    pub local_mock: Option<bool>,
    pub local_response_edited: Option<bool>,
    pub response_body_replaced: Option<bool>,
    pub response_body_preread: Option<bool>,
    pub dns_ms: Option<i64>,
    pub tcp_ms: Option<i64>,
    pub proxy_dns_ms: Option<i64>,
    pub proxy_tcp_ms: Option<i64>,
    pub proxy_tls_ms: Option<i64>,
    pub proxy_connect_ms: Option<i64>,
    pub tls_ms: Option<i64>,
    pub request_rules_ms: Option<i64>,
    pub response_rules_ms: Option<i64>,
    pub rule_delay_ms: Option<i64>,
    pub conn_ready_at_ms: Option<i64>,
    pub request_sent_at_ms: Option<i64>,
    pub first_response_byte_at_ms: Option<i64>,
    pub upstream_headers_at_ms: Option<i64>,
    pub first_body_byte_ms: Option<i64>,
    pub first_downstream_write_at_ms: Option<i64>,
    pub first_downstream_flush_at_ms: Option<i64>,
    pub body_end_ms: Option<i64>,
    pub end_reason: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TapStreamProgress {
    pub last_activity_ms: Option<i64>,
    pub sse_comment_count: i64,
    pub first_sse_comment_ms: Option<i64>,
    pub last_sse_comment_ms: Option<i64>,
    pub first_sse_event_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TapDiagnostics {
    pub timing: Option<Box<TapTiming>>,
    pub stream_progress: Option<TapStreamProgress>,
    pub capture_active: Option<bool>,
    pub headers_ms: Option<i64>,
    pub sse_truncated: bool,
    pub ws_truncated: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapFlowSummary {
    #[serde(flatten)]
    pub diagnostics: TapDiagnostics,
    pub id: i64,
    pub commit_seq: i64,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub status: i32,
    pub protocol: String,
    pub content_type: String,
    pub req_size: i64,
    pub res_size: i64,
    pub duration_ms: i64,
    pub is_websocket: bool,
    pub ws_frame_count: i64,
    pub is_sse: bool,
    pub sse_event_count: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub matched_rules: Vec<TapRuleHit>,
    pub created_at: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapFlowsPage {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub flows: Vec<TapFlowSummary>,
    pub next_cursor: Option<i64>,
    pub commit_seq: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapBodyRef {
    pub captured_size: i64,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapSseEvent {
    pub truncated: bool,
    pub offset_ms: i64,
    pub event: String,
    pub id: Option<String>,
    pub data: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapFlowDetail {
    #[serde(flatten)]
    pub summary: TapFlowSummary,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub request_headers: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub response_headers: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub request_trailers: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub response_trailers: BTreeMap<String, Vec<String>>,
    pub upstream_protocol: Option<String>,
    pub error: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub sse_events: Vec<TapSseEvent>,
    pub request_body: TapBodyRef,
    pub response_body: TapBodyRef,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapBodyChunk {
    pub data: String,
    pub encoding: String,
    pub offset: i64,
    pub next_offset: i64,
    pub has_more: bool,
    pub truncated: bool,
    pub decode_error: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapWsFrame {
    pub seq: i64,
    pub direction: String,
    pub opcode: String,
    pub size: i64,
    pub offset_ms: i64,
    pub payload_preview: String,
    pub encoding: String,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapWsFramesPage {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub frames: Vec<TapWsFrame>,
    pub next_after_seq: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapRuleGroup {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapBreakpointRule {
    pub id: String,
    pub pattern: String,
    pub stage: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapRuleset {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub groups: Vec<TapRuleGroup>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub values: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub breakpoints: Vec<TapBreakpointRule>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapPendingBreakpoint {
    pub id: String,
    pub stage: String,
    pub method: String,
    pub url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: Option<String>,
    pub status: i32,
    pub body_editable: bool,
    pub deadline: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapBreakpointEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapComposeRequest {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, Vec<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapComposeResponse {
    pub flow_id: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapSettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass_hosts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_mb: Option<u32>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapCertificateInfo {
    pub path: String,
    pub proxy_addr: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub lan_addrs: Vec<String>,
    pub lan_enabled: bool,
    pub lan_addr: Option<String>,
    pub cert_download_url: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapFlowFilter {
    pub host: Option<String>,
    pub path: Option<String>,
    pub method: Option<String>,
    pub status: Option<u16>,
    pub keyword: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TapLiveUpdate {
    pub timing: Option<Box<TapTiming>>,
    pub stream_progress: Option<TapStreamProgress>,
    pub res_size: Option<i64>,
    pub commit_seq: i64,
    pub flow_id: i64,
    pub count: i64,
    pub total: i64,
    pub truncated: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub events: Vec<TapSseEvent>,
    pub last_frame_seq: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum TapStreamEvent {
    Flow(TapFlowSummary),
    Sse(TapLiveUpdate),
    Ws(TapLiveUpdate),
    Cursor { commit_seq: i64 },
    Reset { commit_seq: i64 },
    Breakpoints { pending_count: usize },
}

impl TapFlowSummary {
    pub fn apply_live_update(&mut self, update: &TapLiveUpdate, websocket: bool) {
        if update.commit_seq <= self.commit_seq {
            return;
        }
        if websocket {
            self.is_websocket = true;
            self.ws_frame_count = update.total;
            self.diagnostics.ws_truncated |= update.truncated;
        } else {
            self.is_sse = true;
            self.sse_event_count = update.total;
            self.diagnostics.sse_truncated |= update.truncated;
        }
        self.commit_seq = update.commit_seq;
        if let Some(size) = update.res_size {
            self.res_size = size;
        }
        if let Some(timing) = &update.timing {
            self.diagnostics.timing = Some(timing.clone());
        }
        if let Some(progress) = &update.stream_progress {
            self.diagnostics.stream_progress = Some(progress.clone());
        }
    }
}

pub fn merge_flows(
    existing: &mut Vec<TapFlowSummary>,
    incoming: impl IntoIterator<Item = TapFlowSummary>,
    max_items: usize,
) {
    let mut by_id: BTreeMap<i64, TapFlowSummary> = BTreeMap::new();
    for flow in existing.drain(..) {
        match by_id.get(&flow.id) {
            Some(current) if current.commit_seq > flow.commit_seq => {}
            _ => {
                by_id.insert(flow.id, flow);
            }
        }
    }
    for flow in incoming {
        match by_id.get(&flow.id) {
            Some(current) if current.commit_seq > flow.commit_seq => {}
            _ => {
                by_id.insert(flow.id, flow);
            }
        }
    }
    *existing = by_id.into_values().rev().take(max_items).collect();
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TapDiagnosisStatus {
    pub owner: String,
    pub remaining_secs: u64,
    pub max_remaining_secs: u64,
    pub taken_over: bool,
}
