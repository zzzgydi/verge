use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::state::AuthContext;
use crate::domain::{AppError, RunMode};

pub type BoxFutureResult<T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + Send>>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpActiveProfileSummary {
    pub id: String,
    pub name: String,
}

// The TypeScript MCP SDK expects an object for each top-level property.
// An empty schema accepts the same JSON values as the boolean schema true.
fn any_json_value(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({})
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum McpHelperStatus {
    NotInstalled,
    Ready {
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper_version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bundled_version: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        upgrade_available: bool,
    },
    Incompatible {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        protocol_version: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper_version: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTunFailureAlert {
    pub id: u64,
    pub reason: String,
    pub initial_detail: String,
    pub last_error: String,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backoff_seconds: Vec<u64>,
    pub occurred_at: i64,
    pub diagnostics: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpStartupConfigQuarantine {
    pub backup_dir: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDesktopCapabilities {
    pub system_proxy_supported: bool,
    pub desktop_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_desktop: Option<String>,
    pub global_hotkey_uses_portal: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpGlobalHotkeyStatus {
    pub backend: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_trigger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAutomaticChecks {
    pub app: bool,
    pub mihomo: bool,
    pub tap: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpAutomaticChecksPatch {
    /// Enable/disable automatic Verge app update checks.
    pub app: Option<bool>,
    /// Enable/disable automatic Mihomo sidecar update checks.
    pub mihomo: Option<bool>,
    /// Enable/disable automatic Verge Tap sidecar update checks.
    pub tap: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpExternalControllerSummary {
    pub enabled: bool,
    pub address: String,
    pub has_secret: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpStatusOutput {
    pub core_running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mixed_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_lan: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_proxy_enabled: Option<bool>,
    pub tun_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<McpActiveProfileSummary>,
    pub profile_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub data_directory: String,
    pub helper_status: McpHelperStatus,
    pub external_controller: McpExternalControllerSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tun_failure_alert: Option<McpTunFailureAlert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_config_quarantine: Option<McpStartupConfigQuarantine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_capabilities: Option<McpDesktopCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_hotkey_status: Option<McpGlobalHotkeyStatus>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProxyNodeSummary {
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProxyGroupSummary {
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    pub member_count: usize,
    pub members: Vec<McpProxyNodeSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProxiesOutput {
    pub groups: Vec<McpProxyGroupSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpConnectionEntry {
    pub id: String,
    pub network: String,
    pub host: String,
    pub destination: String,
    pub upload: u64,
    pub download: u64,
    pub start: String,
    pub rule: String,
    pub rule_payload: String,
    pub chains: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpConnectionsOutput {
    pub upload_total: u64,
    pub download_total: u64,
    pub total_connections: usize,
    pub matched_connections: usize,
    pub connections: Vec<McpConnectionEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_connections: Option<Vec<McpConnectionEntry>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleItem {
    pub kind: String,
    pub payload: String,
    pub proxy: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRulesOutput {
    pub total_rules: usize,
    pub matched_rules: usize,
    pub rules: Vec<McpRuleItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleCountBucket {
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRulesSummaryOutput {
    pub total_rules: usize,
    pub by_type: Vec<McpRuleCountBucket>,
    pub by_target: Vec<McpRuleCountBucket>,
    pub top_rules: Vec<McpRuleItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpLogItem {
    pub source: crate::domain::LogSource,
    pub level: String,
    pub payload: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpLogsOutput {
    pub count: usize,
    pub logs: Vec<McpLogItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDoctorFinding {
    pub code: String,
    pub severity: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDoctorMeasurement {
    pub node: String,
    pub target: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    pub captured_at: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpFailoverEventSummary {
    pub id: String,
    pub timestamp: u64,
    pub group: String,
    pub from_node: String,
    pub to_node: String,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuntimeAuditSummary {
    pub severity: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDiagnosticsReportOutput {
    pub report_id: u64,
    pub captured_at: u64,
    pub completed_at: u64,
    pub partial: bool,
    pub all_local_passed: bool,
    pub findings: Vec<McpDoctorFinding>,
    pub measurements: Vec<McpDoctorMeasurement>,
    pub suggestions: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDoctorOutput {
    pub core_running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_proxy_enabled: Option<bool>,
    pub tun_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<McpActiveProfileSummary>,
    pub observe_enabled: bool,
    pub active_probes_enabled: bool,
    pub failover_enabled: bool,
    pub recent_failover_events: Vec<McpFailoverEventSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_report: Option<McpDiagnosticsReportOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub static_config_audit: Option<McpRuntimeAuditSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tun_failure_alert: Option<McpTunFailureAlert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_config_quarantine: Option<McpStartupConfigQuarantine>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTailscaleSettingsSummary {
    pub enabled: bool,
    pub hostname: String,
    pub route_ips: bool,
    pub magic_dns: bool,
    pub subnets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_node: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTailscaleStatusOutput {
    pub enabled: bool,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_node: Option<String>,
    pub subnets: Vec<String>,
    pub settings: McpTailscaleSettingsSummary,
    pub has_login_url: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProfileSummary {
    pub id: String,
    pub name: String,
    pub source_kind: String,
    pub is_active: bool,
    pub updated_at: i64,
    pub rule_count: usize,
    pub proxy_group_count: usize,
    pub consecutive_failures: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProfilesOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_profile_id: Option<String>,
    pub profiles: Vec<McpProfileSummary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDelayTestOutput {
    pub proxy: String,
    pub url: String,
    pub timeout_ms: u32,
    pub delay_ms: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpGroupDelayItem {
    pub proxy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    pub reachable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpGroupDelayOutput {
    pub group: String,
    pub url: String,
    pub timeout_ms: u32,
    pub tested_count: usize,
    pub reachable_count: usize,
    pub results: Vec<McpGroupDelayItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpExplainRuleOutput {
    pub target: String,
    pub normalized_host: String,
    pub target_kind: String,
    pub matched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    pub note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpMergeKeyChange {
    pub key: String,
    pub change_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpMergePreviewOutput {
    pub profile_id: String,
    pub changed_keys: Vec<String>,
    pub changes: Vec<McpMergeKeyChange>,
    pub note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSetModeOutput {
    pub mode: String,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSelectProxyOutput {
    pub group: String,
    pub proxy: String,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSelectFastestProxyOutput {
    pub group: String,
    pub selected_proxy: String,
    pub delay_ms: u32,
    pub retested: bool,
    pub candidates_considered: usize,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpCloseConnectionsOutput {
    pub closed_count: usize,
    pub closed_ids: Vec<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSwitchProfileOutput {
    pub profile_id: String,
    pub profile_name: String,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateProfileOutput {
    pub profile_id: String,
    pub profile_name: String,
    pub updated_at: i64,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAddRuleOutput {
    pub rule: String,
    pub dry_run: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pipeline_disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_diff: Option<McpMergePreviewOutput>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpPipelineWarning {
    pub step_id: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpPipelineGetOutput {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    pub revision: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled_override: Option<bool>,
    pub step_count: usize,
    #[schemars(schema_with = "any_json_value")]
    pub pipeline: serde_json::Value,
    pub pipeline_yaml: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<McpPipelineWarning>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpPipelineMutationOutput {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    pub applied: bool,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    pub revision: String,
    pub enabled: bool,
    pub step_count: usize,
    #[schemars(schema_with = "any_json_value")]
    pub pipeline: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpPipelinePreviewOutput {
    pub scope: String,
    pub profile_id: String,
    pub profile_name: String,
    pub revision: String,
    pub mihomo_valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mihomo_validation_error: Option<String>,
    pub changed_keys: Vec<String>,
    pub changes: Vec<McpMergeKeyChange>,
    pub warnings: Vec<McpPipelineWarning>,
    #[schemars(schema_with = "any_json_value")]
    pub pipeline: serde_json::Value,
    pub note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeReference {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    pub pipeline_enabled: bool,
    pub step_id: String,
    pub step_name: String,
    pub step_enabled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpIpFamilyObservation {
    pub ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_type: Option<String>,
    pub probed_at: i64,
    pub provider_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeMetricsSummary {
    /// Ordered dialer node IDs from entry hop to immediate relay before landing (`[]` for direct).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialers: Vec<String>,
    /// 16-hex SHA-256 digest of target and dialer connection parameters (rename-invariant).
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    pub probed_at: i64,
    /// True when the cached metrics were recorded against a different route `revision`
    /// or dialer chain than the node's current parameters (e.g. rotated credentials or changed dialer).
    pub revision_stale: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodePoolEntry {
    /// Node source bucket: `"manual"`, `"subscription"`, or `"provider"`.
    #[serde(default)]
    pub source: String,
    /// Human-readable source bucket label: `"Manual"`, `"Subscription"`, or `"Provider"`.
    #[serde(default)]
    pub source_label: String,
    /// Node source origin: `"manual"`, `"subscription"`, or `"provider"`.
    pub origin: String,
    /// 8-character node ID for `"manual"` and `"subscription"` nodes; `None` for read-only `"provider"` nodes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// Canonical node reference (`manual:<id>`, `sub:<profile_id>:<id>`, or `provider:<profile_id>:<provider>:<name>`).
    pub node_ref: String,
    /// Effective display name (or runtime `PROTO · server:port` fallback for unnamed manual nodes).
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub protocol: String,
    pub hidden: bool,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Canonical SHA-256 content fingerprint (present for `manual` and `subscription`, NEVER fabricated for `provider`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_fp: Option<String>,
    /// Advisory `(protocol, server, port)` grouping key (NEVER fabricated for `provider`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_fp: Option<String>,
    /// Credential-redacted proxy mapping (NEVER fabricated for `provider`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    /// Permanent cached node metrics (exit IPv4/IPv6, ASN, latency) from `profiles/node-metrics.json`, if probed.
    /// Never populated for read-only `provider` nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<McpNodeMetricsSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<McpNodeReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
}

/// Shared node pool entry type consumed by MCP and GUI IPC (`ListNodes`).
pub type McpNodeSummary = McpNodePoolEntry;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodesListOutput {
    pub revision: u64,
    pub source: String,
    pub include_hidden: bool,
    pub total_count: usize,
    pub hidden_filtered_count: usize,
    pub nodes: Vec<McpNodePoolEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "NodeUpsertArgs")]
pub struct McpNodeUpsertInput {
    /// Omit to create new manual node(s) (8 lowercase hex digits); provide an existing `node_id` to update a single node in place (preserving `node_id` across password/session rotations). Rejected when `yaml` defines multiple proxy entries.
    pub node_id: Option<String>,
    /// Optional human-readable display name for single-node upsert. Pass empty string "" to clear and use runtime `PROTO · server:port`. Rejected when `yaml` defines multiple proxy entries (set per-node `name` in YAML or omit `display_name`).
    pub display_name: Option<String>,
    /// Optional node tags (deduplicated, trimmed). Applied to every imported node on batch YAML creation; omit when updating a single node to keep existing tags.
    pub tags: Option<Vec<String>>,
    /// Single proxy share URI (`socks5://`, `vless://`, `ss://`). Mutually exclusive with `yaml` and `proxy`.
    pub uri: Option<String>,
    /// Native Mihomo proxy YAML: accepts a single proxy mapping, a bare YAML sequence (`- type: ...`), or a `{ proxies: [...] }` list. Multi-entry YAML validates upfront and imports atomically (single disk write, single revision bump, single Undo snapshot; duplicate content creates distinct nodes). Mutually exclusive with `uri` and `proxy`.
    pub yaml: Option<String>,
    /// Structured Mihomo single proxy mapping object (`type`, `server`, `port`, credentials, etc.). Mutually exclusive with `uri` and `yaml`. Keep `[REDACTED]` on unchanged credentials for same destination to auto-preserve secrets.
    pub proxy: Option<serde_json::Value>,
    /// Optional optimistic-concurrency revision returned by `verge_nodes_list`; write is rejected with Conflict on mismatch.
    pub expected_revision: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeUpsertOutput {
    pub node_id: String,
    #[serde(default)]
    pub node_ids: Vec<String>,
    pub revision: u64,
    pub created: bool,
    pub reloaded_core: bool,
    #[serde(default)]
    pub count: usize,
    #[schemars(schema_with = "any_json_value")]
    pub node: serde_json::Value,
    #[serde(default)]
    pub nodes: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeSetHiddenOutput {
    pub target: String,
    pub hidden: bool,
    pub changed: bool,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeDeleteOutput {
    pub deleted: bool,
    pub blocked_by_references: bool,
    pub needs_confirmation: bool,
    pub node_id: String,
    pub effective_name: String,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<McpNodeReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected_composed_profiles: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "NodeProbeIpArgs")]
pub struct McpNodeProbeIpInput {
    /// Manual or subscription node IDs (8-char hex pool IDs) to probe via an isolated ephemeral `verge-mihomo` process (combined batch limit: 24 targets per call).
    pub node_ids: Option<Vec<String>>,
    /// Node references (`manual:<id>` or `sub:<profile_id>:<id>`) to probe (combined batch limit: 24 targets per call). Read-only `provider:...` refs are rejected.
    pub node_refs: Option<Vec<String>>,
    /// Optional ordered dialer pool node IDs `[entry, ..., immediate_dialer]` overriding the target's native/composed `dialer-proxy` chain (`[]` probes direct without dialers). Omit to respect the target's existing composed or native chain.
    pub dialers: Option<Vec<String>>,
    /// Optional profile ID for compiled manual-node `dialer-proxy` chains when `dialers` is omitted. Subscription nodes always use the original `source.yaml` proxies.
    pub profile_id: Option<String>,
    /// Optional per-node probe timeout in seconds (clamped to 5..=30, default 15).
    pub timeout_secs: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeProbeResultItem {
    pub node_ref: String,
    pub node_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialers: Vec<String>,
    pub revision: String,
    pub provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6_error: Option<String>,
    pub probed_at: i64,
    pub metrics_saved: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeProbeIpOutput {
    pub probed_count: usize,
    pub succeeded_count: usize,
    pub timeout_secs: u64,
    pub provider: String,
    pub results: Vec<McpNodeProbeResultItem>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "NodeDelayTestArgs")]
pub struct McpNodeDelayTestInput {
    /// Node references to test (1..=24 per call): `manual:<id>`, `sub:<profile_id>:<id>`, or `provider:<profile_id>:<provider>:<name>`.
    pub node_refs: Vec<String>,
    /// Optional public HTTP(S) delay test URL (default `https://www.gstatic.com/generate_204`; blocks loopback/private/local/credentialed URLs).
    pub url: Option<String>,
    /// Optional timeout per node in milliseconds (1..=60000, default 5000).
    pub timeout_ms: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeDelayResultItem {
    pub node_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    pub reachable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub metrics_saved: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeDelayTestOutput {
    pub url: String,
    pub timeout_ms: u32,
    pub tested_count: usize,
    pub reachable_count: usize,
    pub results: Vec<McpNodeDelayResultItem>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "NodeCompareRoutesArgs")]
pub struct McpNodeCompareRoutesInput {
    /// Exit pool node ID (8-char hex ID from `verge_nodes_list`) to test direct and through each relay.
    pub node_id: String,
    /// 1..=23 distinct relay pool node IDs (each distinct from `node_id`) to compare against direct.
    pub relays: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeRouteCompareItem {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialers: Vec<String>,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<McpIpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_error: Option<String>,
    pub probed_at: i64,
    pub metrics_saved: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNodeCompareRoutesOutput {
    pub node_id: String,
    pub provider: String,
    pub route_count: usize,
    pub succeeded_count: usize,
    pub routes: Vec<McpNodeRouteCompareItem>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNetworkTestSite {
    pub id: String,
    pub name: String,
    pub url: String,
    pub custom: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpAddCustomSiteInput {
    /// Display name for the custom connectivity test site (max 48 chars).
    pub name: String,
    /// Public HTTP(S) URL for the custom test site.
    pub url: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpCustomIpFieldMapping {
    /// Dot-separated JSON field path for IP address (required when `format == "json"`).
    pub ip_path: String,
    #[serde(default)]
    pub country_path: String,
    #[serde(default)]
    pub region_path: String,
    #[serde(default)]
    pub city_path: String,
    #[serde(default)]
    pub org_path: String,
    #[serde(default)]
    pub asn_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_type_path: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpCustomIpProviderInput {
    /// Display name for the custom IP provider.
    pub name: String,
    /// Public HTTPS URL for IPv4 exit IP probing (no credentials or local/private hosts).
    pub ipv4_url: String,
    /// Optional public HTTPS URL for IPv6 exit IP probing.
    #[serde(default)]
    pub ipv6_url: String,
    /// Response format: `"plain_text"` (default) or `"json"`.
    #[serde(default)]
    pub format: Option<String>,
    /// JSON field mapping (required when `format == "json"`).
    #[serde(default)]
    pub mapping: Option<McpCustomIpFieldMapping>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpCustomIpProviderSummary {
    pub name: String,
    pub ipv4_url: String,
    pub ipv6_url: String,
    pub format: String,
    pub mapping: McpCustomIpFieldMapping,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpIpProviderSettingsSummary {
    pub active: String,
    pub custom: McpCustomIpProviderSummary,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpIpProviderPresetInfo {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6_url: Option<String>,
    pub format: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNetworkTestConfigOutput {
    pub custom_sites: Vec<McpNetworkTestSite>,
    pub ip_provider: McpIpProviderSettingsSummary,
    pub presets: Vec<McpIpProviderPresetInfo>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateNetworkTestConfigArgs")]
pub struct McpUpdateNetworkTestConfigInput {
    /// Add a custom public HTTP(S) test site to `network-test-sites.json`.
    pub add_custom_site: Option<McpAddCustomSiteInput>,
    /// Remove an existing custom test site by its ID.
    pub remove_custom_site_id: Option<String>,
    /// Switch active IP/ASN probe provider: `"auto"`, `"cloudflare"`, `"ipsb"`, `"ipinfo"`, `"ipapi_co"`, `"ipify"`, or `"custom"`.
    pub ip_provider_active: Option<String>,
    /// Update the custom HTTPS IP provider configuration (requires `confirmed: true`).
    pub custom_ip_provider: Option<McpCustomIpProviderInput>,
    /// Must be true when setting/changing `custom_ip_provider` endpoints or switching active provider to `"custom"`.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateNetworkTestConfigOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub current: McpNetworkTestConfigOutput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpComposeProfileOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    pub name: String,
    pub dry_run: bool,
    pub saved: bool,
    pub yaml: String,
    pub node_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_node_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub revision: u64,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpCompositionOutput {
    pub profile_id: String,
    pub profile_name: String,
    #[schemars(schema_with = "any_json_value")]
    pub recipe: serde_json::Value,
    pub has_previous_snapshot: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_node_ids: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleSetItem {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    pub source: String,
    pub behavior: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub has_managed_file: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payload: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<u64>,
    pub builtin: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRoutingTemplate {
    pub id: String,
    pub routing: crate::domain::ComposedRouting,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleSetsListOutput {
    pub rulesets: Vec<McpRuleSetItem>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub references: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<String>,
    pub templates: Vec<McpRoutingTemplate>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "RuleSetUpsertArgs")]
pub struct McpRuleSetUpsertInput {
    /// Unique ruleset ID (ASCII letters/digits/hyphens/underscores, cannot overwrite built-in IDs).
    pub id: String,
    /// Display name for the ruleset.
    pub name: String,
    /// Optional category label (e.g. "custom", "ai", "streaming").
    pub category: Option<String>,
    /// Ruleset source type: `"inline"` or `"http"`. Local `"file"` sources are rejected over MCP.
    pub source: String,
    /// Mihomo rule-provider behavior: `"domain"`, `"ipcidr"`, or `"classical"`.
    pub behavior: String,
    /// Ruleset format: `"yaml"`, `"text"`, or `"mrs"` (`"inline"` requires `"yaml"`).
    pub format: String,
    /// Public HTTP(S) URL (required when `source == "http"`; blocks loopback/private/local/credentialed URLs).
    pub url: Option<String>,
    /// Inline rule payload entries (required when `source == "inline"`).
    pub payload: Option<Vec<String>>,
    /// Optional refresh interval in seconds for `"http"` rulesets.
    pub interval: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleSetUpsertOutput {
    pub created: bool,
    pub ruleset: McpRuleSetItem,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRuleSetDeleteOutput {
    pub deleted: bool,
    pub needs_confirmation: bool,
    pub blocked_by_references: bool,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpMergeApplyOutput {
    pub applied: bool,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNetworkSettingsSummary {
    pub mixed_port: u16,
    pub allow_lan: bool,
    pub ipv6: bool,
    pub unified_delay: bool,
    pub log_level: String,
    pub dns_override_enabled: bool,
    pub dns_yaml: String,
    pub system_proxy_enabled: bool,
    pub tun_enabled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProfileDetailOutput {
    pub id: String,
    pub name: String,
    pub source_kind: String,
    pub is_active: bool,
    pub auto_update_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_interval_minutes: Option<u64>,
    pub updated_at: i64,
    pub proxy_count: usize,
    pub proxy_group_count: usize,
    pub rule_count: usize,
    pub top_level_keys: Vec<String>,
    pub yaml: String,
    pub yaml_truncated: bool,
    pub total_yaml_chars: usize,
    pub script_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_active: Option<String>,
    #[serde(default)]
    pub script_has_published: bool,
    pub script_draft: String,
    #[serde(default)]
    pub script_has_draft: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script_revision: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpGlobalLayersOutput {
    pub merge_yaml: String,
    pub global_merge_enabled: bool,
    pub merge_rule_count: usize,
    pub global_script_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_script_active: Option<String>,
    #[serde(default)]
    pub global_script_has_published: bool,
    pub global_script_draft: String,
    #[serde(default)]
    pub global_script_has_draft: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub global_script_revision: String,
    pub dns_yaml: String,
    pub network_settings: McpNetworkSettingsSummary,
    pub undo_history_count: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpMergedProfilePreviewOutput {
    pub profile_id: String,
    pub profile_name: String,
    pub source_kind: String,
    pub is_active: bool,
    pub proxy_count: usize,
    pub proxy_group_count: usize,
    pub rule_count: usize,
    pub top_level_keys: Vec<String>,
    pub mihomo_valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mihomo_validation_error: Option<String>,
    pub merged_yaml: String,
    pub yaml_truncated: bool,
    pub total_yaml_chars: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpScriptDiffSummary {
    pub proxy_count_before: usize,
    pub proxy_count_after: usize,
    pub proxies_added: Vec<String>,
    pub proxies_removed: Vec<String>,
    pub proxies_modified: Vec<String>,
    pub proxy_group_count_before: usize,
    pub proxy_group_count_after: usize,
    pub proxy_groups_added: Vec<String>,
    pub proxy_groups_removed: Vec<String>,
    pub proxy_groups_modified: Vec<String>,
    pub rule_count_before: usize,
    pub rule_count_after: usize,
    pub rules_added_sample: Vec<String>,
    pub rules_removed_sample: Vec<String>,
    pub changed_top_level_keys: Vec<String>,
    pub diff_preview: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpPreviewScriptOutput {
    pub scope: String,
    pub profile_id: String,
    pub profile_name: String,
    pub enabled: bool,
    pub mihomo_valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mihomo_validation_error: Option<String>,
    pub console_logs: Vec<String>,
    pub warnings: Vec<String>,
    pub diff: McpScriptDiffSummary,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpCreateLocalProfileOutput {
    pub profile_id: String,
    pub name: String,
    pub activated: bool,
    pub proxy_count: usize,
    pub proxy_group_count: usize,
    pub rule_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateProfileYamlOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub profile_id: String,
    pub profile_name: String,
    pub source_kind: String,
    pub reloaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSetScriptOutput {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub has_draft: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub revision: String,
    pub reloaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<McpScriptDiffSummary>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateProfileMetaOutput {
    pub profile_id: String,
    pub name: String,
    pub source_kind: String,
    pub auto_update_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_interval_minutes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpDeleteProfileOutput {
    pub deleted: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    pub profile_id: String,
    pub profile_name: String,
    pub source_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateNetworkSettingsArgs")]
pub struct McpUpdateNetworkSettingsInput {
    /// Mixed HTTP/SOCKS listen port (1..=65535). High-impact: may interrupt active connections.
    pub mixed_port: Option<u16>,
    /// Allow LAN devices to connect to the local proxy port.
    pub allow_lan: Option<bool>,
    /// Enable IPv6 handling in Mihomo.
    pub ipv6: Option<bool>,
    /// Enable unified delay calculation.
    pub unified_delay: Option<bool>,
    /// Mihomo log level: silent, error, warning, info, or debug.
    pub log_level: Option<String>,
    /// Toggle OS system proxy. High-impact: may briefly interrupt active connections or this MCP session.
    pub system_proxy_enabled: Option<bool>,
    /// Toggle TUN virtual interface. High-impact: may briefly interrupt active connections or this MCP session.
    pub tun_enabled: Option<bool>,
    /// Toggle Verge DNS override layer. High-impact: changes system DNS resolution.
    pub dns_override_enabled: Option<bool>,
    /// Optional inner YAML mapping for Mihomo `dns` section (without outer `dns:` key).
    pub dns_yaml: Option<String>,
    /// Set true only after presenting the impact preview and getting explicit user confirmation for high-impact connectivity changes. Low-risk changes (log_level, unified_delay) apply directly.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateNetworkSettingsOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub current_settings: McpNetworkSettingsSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRevertChangeOutput {
    pub reverted: bool,
    pub snapshot_id: String,
    pub change_kind: String,
    pub target: String,
    pub remaining_snapshots: usize,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSystemProxySettingsSummary {
    pub host: String,
    pub bypass: Vec<String>,
    pub effective_bypass: Vec<String>,
    pub use_default_bypass: bool,
    pub validate_bypass: bool,
    pub pac_mode: bool,
    pub pac_script: String,
    pub guard_enabled: bool,
    pub guard_interval_secs: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpProxyProtocolStatus {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAutoProxyStatus {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSystemProxyServiceStatus {
    pub service: String,
    pub http: McpProxyProtocolStatus,
    pub https: McpProxyProtocolStatus,
    pub socks: McpProxyProtocolStatus,
    pub auto_proxy: McpAutoProxyStatus,
    pub bypass: Vec<String>,
    pub partial_enabled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSystemProxyStateSummary {
    pub enabled: bool,
    pub recovery_pending: bool,
    pub services: Vec<McpSystemProxyServiceStatus>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpSystemProxyOutput {
    pub settings: McpSystemProxySettingsSummary,
    pub state: McpSystemProxyStateSummary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateSystemProxyArgs")]
pub struct McpUpdateSystemProxyInput {
    /// Toggle OS system proxy on or off. High-impact: requires confirmed=true after user confirmation.
    pub enabled: Option<bool>,
    /// Proxy host IP or hostname (default 127.0.0.1). High-impact: requires confirmed=true when changed.
    pub host: Option<String>,
    /// Replace the entire custom bypass list (mutually exclusive with add_bypass / remove_bypass). Clearing a non-empty list requires confirmed=true.
    pub bypass: Option<Vec<String>>,
    /// Incrementally append custom bypass entries without clearing existing ones (mutually exclusive with bypass). Low-risk: applies directly.
    pub add_bypass: Option<Vec<String>>,
    /// Incrementally remove specific custom bypass entries (mutually exclusive with bypass). Low-risk: applies directly.
    pub remove_bypass: Option<Vec<String>>,
    /// Prepend Verge's default local/LAN bypass list. Setting to false is high-impact and requires confirmed=true.
    pub use_default_bypass: Option<bool>,
    /// Validate bypass entries against standard host/CIDR/wildcard syntax.
    pub validate_bypass: Option<bool>,
    /// Toggle PAC auto-proxy mode instead of manual HTTP/HTTPS/SOCKS proxy. High-impact: requires confirmed=true when changed.
    pub pac_mode: Option<bool>,
    /// Custom PAC JavaScript template (supports %proxy_host% and %mixed-port%). High-impact: requires confirmed=true when changed.
    pub pac_script: Option<String>,
    /// Enable background system proxy guard to restore unexpected external changes. Low-risk: applies directly.
    pub guard_enabled: Option<bool>,
    /// System proxy guard polling interval in seconds (1..=86400). Low-risk: applies directly.
    pub guard_interval_secs: Option<u64>,
    /// Set true only after showing the returned impact preview to the user for high-impact changes (enabled, host, pac_mode, pac_script, use_default_bypass=false, or clearing bypass).
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateSystemProxyOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub current: McpSystemProxyOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpFailoverPolicy {
    pub enabled: bool,
    pub target_groups: Vec<String>,
    pub failure_threshold: u8,
    pub cooldown_secs: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpFailoverPolicyPatch {
    pub enabled: Option<bool>,
    pub target_groups: Option<Vec<String>>,
    pub failure_threshold: Option<u8>,
    pub cooldown_secs: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpNetworkSceneMatcher {
    SsidExact { value: String },
    SsidPrefix { value: String },
    ServiceName { value: String },
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpNetworkSceneAction {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub select_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub select_node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_proxy: Option<bool>,
}

const fn default_scene_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpNetworkScene {
    pub id: String,
    pub name: String,
    #[serde(default = "default_scene_enabled")]
    pub enabled: bool,
    pub matcher: McpNetworkSceneMatcher,
    pub action: McpNetworkSceneAction,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpNetworkSceneStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_interface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wifi_ssid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_scene_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_scene_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_applied_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAutomationOutput {
    pub observe_enabled: bool,
    pub active_probes_enabled: bool,
    pub failover_policy: McpFailoverPolicy,
    pub recent_failover_events: Vec<McpFailoverEventSummary>,
    pub network_scenes: Vec<McpNetworkScene>,
    pub network_scene_status: McpNetworkSceneStatus,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateAutomationArgs")]
pub struct McpUpdateAutomationInput {
    /// Toggle Network Doctor background observation.
    pub observe_enabled: Option<bool>,
    /// Toggle active connectivity probes in Network Doctor / smart failover.
    pub active_probes_enabled: Option<bool>,
    /// Partial update for smart failover policy (`enabled`, `target_groups`, `failure_threshold`, `cooldown_secs`).
    pub failover_policy: Option<McpFailoverPolicyPatch>,
    /// Replace the entire network scenes list (max 32 rules; mutually exclusive with upsert_scene / delete_scene_id).
    pub network_scenes: Option<Vec<McpNetworkScene>>,
    /// Add or update a single network scene by `id` without touching other scenes (mutually exclusive with network_scenes).
    pub upsert_scene: Option<McpNetworkScene>,
    /// Delete a single network scene by `id` without touching other scenes (mutually exclusive with network_scenes).
    pub delete_scene_id: Option<String>,
    /// Set true only after presenting the impact warning to the user when adding or modifying a network scene whose action sets `system_proxy`.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateAutomationOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub current: McpAutomationOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpRevertFailoverOutput {
    pub event_id: String,
    pub group: String,
    pub restored_node: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateTailscaleSettingsArgs")]
pub struct McpUpdateTailscaleSettingsInput {
    /// Enable or disable Verge's managed Tailscale outbound. High-impact: requires confirmed=true (first-time sign-in requires browser authentication in Verge Settings).
    pub enabled: Option<bool>,
    /// Tailscale device hostname label (1..=63 ASCII letters/digits/hyphens).
    pub hostname: Option<String>,
    /// Route Tailscale CGNAT IPs (100.64.0.0/10) through Tailscale.
    pub route_ips: Option<bool>,
    /// Enable MagicDNS resolution for Tailnet hosts.
    pub magic_dns: Option<bool>,
    /// CIDR subnets accepted and routed through Tailscale (e.g. `["10.10.0.0/16"]`).
    pub subnets: Option<Vec<String>>,
    /// Tailnet IPv4 exit node (e.g. `"100.64.1.1"`), or empty string `""` to clear. High-impact: requires confirmed=true when changed.
    pub exit_node: Option<String>,
    /// Set true to clear the configured exit node (mutually exclusive with a non-empty exit_node). High-impact when clearing an active exit node.
    pub clear_exit_node: Option<bool>,
    /// Set true only after presenting the impact warning to the user for toggling `enabled` or changing `exit_node`.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateTailscaleSettingsOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub settings: McpTailscaleSettingsSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpTailRemoteTarget {
    pub id: String,
    pub name: String,
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAppSettingsOutput {
    pub theme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    pub language: String,
    pub log_limit: u16,
    pub update_channel: String,
    pub auto_update_checks: McpAutomaticChecks,
    pub launch_at_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_hotkey: Option<String>,
    pub tailremote_targets: Vec<McpTailRemoteTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub data_directory: String,
    pub helper_status: McpHelperStatus,
    pub external_controller: McpExternalControllerSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_capabilities: Option<McpDesktopCapabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_hotkey_status: Option<McpGlobalHotkeyStatus>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "UpdateAppSettingsArgs")]
pub struct McpUpdateAppSettingsInput {
    /// UI theme preference: `"system"`, `"light"`, or `"dark"`.
    pub theme: Option<String>,
    /// Custom UI accent color as 6-digit hex (`"#RRGGBB"` or `"RRGGBB"`), or empty string `""` to reset to brand default.
    pub accent_color: Option<String>,
    /// Set true to reset `accent_color` to brand default (mutually exclusive with a non-empty `accent_color`).
    pub clear_accent_color: Option<bool>,
    /// UI language locale (e.g. `"en"`, `"zh-CN"`).
    pub language: Option<String>,
    /// GUI log viewer ring limit (100..=5000).
    pub log_limit: Option<u16>,
    /// Update channel: `"stable"` or `"beta"`.
    pub update_channel: Option<String>,
    /// Partial patch for automatic update check flags (`app`, `mihomo`, `tap`).
    pub auto_update_checks: Option<McpAutomaticChecksPatch>,
    /// Global show/hide window hotkey (e.g. `"CmdOrCtrl+Shift+V"`), or empty string `""` to disable.
    pub global_hotkey: Option<String>,
    /// Set true to clear/disable the global hotkey (mutually exclusive with a non-empty global_hotkey).
    pub clear_global_hotkey: Option<bool>,
    /// Saved TailRemote HTTPS `.ts.net` desktop bookmarks (up to 64 entries).
    pub tailremote_targets: Option<Vec<McpTailRemoteTarget>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateAppSettingsOutput {
    pub applied: bool,
    pub changes_summary: Vec<String>,
    pub current: McpAppSettingsOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpAppUpdateStatusOutput {
    pub channel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_version: Option<String>,
    pub latest_version: String,
    pub update_available: bool,
    pub asset_url: String,
    pub note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateGeoDataOutput {
    pub updated: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub summary: String,
}

/// Static compatibility hint surfaced when `verge-tapd` reports `status.diagnostics == false`.
pub const TAP_LEGACY_DIAGNOSTICS_HINT: &str = "Update legacy verge-tapd for on-demand diagnostics, sanitized section pagination and event waiting.";

pub fn tap_diagnostics_compatibility_hint(
    capability: crate::tap::TapDiagnosticsCapability,
) -> Option<String> {
    capability
        .is_legacy()
        .then(|| TAP_LEGACY_DIAGNOSTICS_HINT.to_owned())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapStatusOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<crate::tap::TapDiagnosisStatus>,
    pub running: bool,
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_addr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_trusted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_version: Option<String>,
    pub diagnostics_capability: crate::tap::TapDiagnosticsCapability,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compatibility_hint: Option<String>,
    pub capture_count: i64,
    pub commit_seq: i64,
    pub scope_mode: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapFlowSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(flatten)]
    pub diagnostics: crate::tap::TapDiagnostics,
    pub id: i64,
    pub commit_seq: i64,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub status: i32,
    pub protocol: String,
    pub content_type: String,
    pub req_size: i64,
    pub res_size: i64,
    pub duration_ms: i64,
    pub is_sse: bool,
    pub sse_event_count: i64,
    pub is_websocket: bool,
    pub ws_frame_count: i64,
    pub created_at: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapFlowsOutput {
    pub flows: Vec<McpTapFlowSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<i64>,
    pub commit_seq: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapConfigOutput {
    pub running: bool,
    pub paused: bool,
    pub binary_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_addr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_trusted: Option<bool>,
    pub scope_mode: String,
    pub upstream_mode: String,
    pub domains: Vec<String>,
    pub processes: Vec<String>,
    pub bypass_hosts: Vec<String>,
    pub block_quic: bool,
    pub storage_mb: u32,
    pub loop_guard: String,
    pub run_mode: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "TapUpdateScopeArgs")]
pub struct McpTapUpdateScopeInput {
    /// Domains or wildcard suffixes (e.g. `api.example.com`, `*.example.net`) to add incrementally.
    pub add_domains: Option<Vec<String>>,
    /// Domains to remove incrementally from the capture scope.
    pub remove_domains: Option<Vec<String>>,
    /// Process names (e.g. `curl`, `Google Chrome`) to add incrementally.
    pub add_processes: Option<Vec<String>>,
    /// Process names to remove incrementally from the capture scope.
    pub remove_processes: Option<Vec<String>>,
    /// Bypass hosts (skip TLS decryption) to add incrementally.
    pub add_bypass_hosts: Option<Vec<String>>,
    /// Bypass hosts to remove incrementally.
    pub remove_bypass_hosts: Option<Vec<String>>,
    /// Capture scope mode: `"targeted"` or `"all_http"`. Switching to `"all_http"` requires `confirmed: true`.
    pub scope_mode: Option<String>,
    /// Upstream mode after decryption: `"mihomo_loopback"` (default) or `"direct"`.
    pub upstream_mode: Option<String>,
    /// Whether to reject UDP/443 QUIC for captured targets so clients fall back to HTTPS/TCP.
    pub block_quic: Option<bool>,
    /// Local SQLite capture cache size in MB (16..=10240).
    pub storage_mb: Option<u32>,
    /// Must be `true` when switching `scope_mode` from `"targeted"` to `"all_http"`.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapOverriddenRule {
    pub target: String,
    pub rule_kind: String,
    pub rule_payload: String,
    pub rule_proxy: String,
    pub rule: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapUpdateScopeOutput {
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub changes_summary: Vec<String>,
    pub reloaded: bool,
    pub overridden_rules: Vec<McpTapOverriddenRule>,
    pub config: McpTapConfigOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapControlOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<crate::tap::TapDiagnosisStatus>,
    pub applied: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    pub running: bool,
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_addr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_port: Option<u16>,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapSanitizedBody {
    #[serde(default)]
    pub binary: bool,
    pub captured_size: i64,
    #[serde(default)]
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapSanitizedSseEvent {
    pub offset_ms: i64,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub data: String,
    pub truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapSanitizedWsFrame {
    pub seq: i64,
    pub direction: String,
    pub opcode: String,
    pub size: i64,
    pub offset_ms: i64,
    pub binary: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_preview: Option<String>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TapInspectFlowArgs {
    /// Required for temporary captures. Obtain via tap_status.
    #[serde(skip_serializing)]
    pub instance_id: Option<String>,
    pub id: i64,
    #[serde(default)]
    pub include_path: bool,
    #[serde(default)]
    pub include_query: bool,
    #[serde(default)]
    pub include_request_headers: bool,
    #[serde(default)]
    pub include_response_headers: bool,
    #[serde(default)]
    pub include_request_body: bool,
    #[serde(default)]
    pub include_response_body: bool,
    #[serde(default)]
    pub include_sse: bool,
    #[serde(default)]
    pub include_ws: bool,
    #[serde(default)]
    pub max_body_bytes: usize,
    #[serde(default)]
    pub request_body_offset: usize,
    #[serde(default)]
    pub response_body_offset: usize,
    #[serde(default)]
    pub sse_offset: usize,
    #[serde(default)]
    pub max_events: usize,
    #[serde(default)]
    pub ws_after_seq: usize,
    #[serde(default)]
    pub max_frames: usize,
}
impl TapInspectFlowArgs {
    pub fn normalize(&mut self) -> Result<(), AppError> {
        if self.id <= 0
            || self.max_body_bytes > 65536
            || self.max_events > 50
            || self.max_frames > 50
        {
            return Err(AppError::new(
                crate::domain::ErrorCode::InvalidInput,
                "Invalid flow ID or inspection budget",
            ));
        }
        if self.max_body_bytes == 0 {
            self.max_body_bytes = 16384;
        }
        Ok(())
    }
    pub fn parts(&self) -> Vec<&'static str> {
        let mut names = vec!["metadata"];
        for (selected, name) in [
            (self.include_path, "path"),
            (self.include_query, "query"),
            (self.include_request_headers, "request headers"),
            (self.include_response_headers, "response headers"),
            (self.include_request_body, "request body"),
            (self.include_response_body, "response body"),
            (self.include_sse, "SSE"),
            (self.include_ws, "WS"),
        ] {
            if selected {
                names.push(name);
            }
        }
        names
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapSectionStatus {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_sse_offset: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_ws_after_seq: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub budget_exhausted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapInspectFlowOutput {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub request_trailers: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub response_trailers: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<String, TapSectionStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(flatten)]
    pub diagnostics: crate::tap::TapDiagnostics,
    pub id: i64,
    pub commit_seq: i64,
    pub method: String,
    pub scheme: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    pub status: i32,
    pub protocol: String,
    pub content_type: String,
    pub req_size: i64,
    pub res_size: i64,
    pub duration_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub request_headers: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub response_headers: BTreeMap<String, Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_body: Option<McpTapSanitizedBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_body: Option<McpTapSanitizedBody>,
    pub is_sse: bool,
    pub sse_event_count: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sse_events: Vec<McpTapSanitizedSseEvent>,
    pub is_websocket: bool,
    pub ws_frame_count: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ws_frames: Vec<McpTapSanitizedWsFrame>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapRuleGroup {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapBreakpointRule {
    pub id: String,
    pub pattern: String,
    pub stage: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapRulesetOutput {
    pub groups: Vec<McpTapRuleGroup>,
    pub values: BTreeMap<String, String>,
    pub breakpoints: Vec<McpTapBreakpointRule>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "TapUpdateRulesArgs")]
pub struct McpTapUpdateRulesInput {
    /// Full list of Whistle rule groups `{ id, name, enabled, source }` to apply.
    pub groups: Vec<McpTapRuleGroup>,
    /// Optional named Whistle values map (`{ key: value }`).
    pub values: Option<BTreeMap<String, String>>,
    /// Optional list of breakpoint rules `{ id, pattern, stage: "request" | "response", enabled }`.
    pub breakpoints: Option<Vec<McpTapBreakpointRule>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapUpdateRulesOutput {
    pub applied: bool,
    pub ruleset: McpTapRulesetOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "TapComposeArgs")]
pub struct McpTapComposeInput {
    /// Target `http://` or `https://` URL to send through the MitM capture proxy.
    pub url: String,
    /// Optional HTTP method (default `"GET"`).
    pub method: Option<String>,
    /// Optional HTTP request headers (`{ name: [values...] }`).
    pub headers: Option<BTreeMap<String, Vec<String>>>,
    /// Optional request body string.
    pub body: Option<String>,
    /// Must be `true` to confirm sending the request through the capture chain.
    pub confirmed: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapComposeOutput {
    pub sent: bool,
    pub needs_confirmation: bool,
    pub risk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_id: Option<i64>,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TapWaitArgs {
    /// Required for temporary captures. Obtain via tap_status.
    #[serde(skip_serializing)]
    pub instance_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_id: Option<i64>,
    pub after_seq: Option<i64>,
    pub host: Option<String>,
    pub kind: Option<String>,
    pub until: Option<String>,
    pub timeout_ms: Option<u32>,
    pub max_events: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct TapWaitOutput {
    pub events: Vec<McpTapFlowSummary>,
    pub flow_snapshot: Option<McpTapFlowSummary>,
    pub next_after_seq: i64,
    pub timed_out: bool,
    pub reset_required: bool,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TapControlArgs {
    /// start, renew, stop, pause, resume, clear_flows.
    pub action: String,
    pub confirmed: Option<bool>,
    /// Temporary start or renewal window from now. Maximum 900 seconds per request, 3600 total.
    pub ttl_secs: Option<u64>,
    /// Explicit capture targets. When both are supplied, both must match.
    pub domains: Option<Vec<String>>,
    pub processes: Option<Vec<String>>,
    /// From tap_status. Required to change a temporary session.
    pub instance_id: Option<String>,
}
impl TapControlArgs {
    pub fn temporary(&self) -> bool {
        self.action == "start"
            && (self.ttl_secs.is_some() || self.domains.is_some() || self.processes.is_some())
    }
    pub fn validate(&self) -> Result<(), AppError> {
        let targets = self.domains.is_some() || self.processes.is_some();
        if self.domains.as_ref().is_some_and(Vec::is_empty)
            || self.processes.as_ref().is_some_and(Vec::is_empty)
            || targets && self.action != "start"
            || self.ttl_secs.is_some() && !matches!(self.action.as_str(), "start" | "renew")
            || self.action == "start" && self.instance_id.is_some()
            || self.temporary() && !targets
            || (self.temporary() || self.action == "renew")
                && !matches!(self.ttl_secs, Some(1..=900))
        {
            return Err(AppError::new(
                crate::domain::ErrorCode::InvalidInput,
                "Use start with explicit targets and ttl_secs (1..900), or renew with ttl_secs",
            ));
        }
        Ok(())
    }
}

pub trait McpBackend: Send + Sync + 'static {
    fn status(&self) -> BoxFutureResult<McpStatusOutput>;
    fn proxies(&self) -> BoxFutureResult<McpProxiesOutput>;
    fn connections(
        &self,
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
        include_closed: bool,
    ) -> BoxFutureResult<McpConnectionsOutput>;
    fn rules(&self, query: Option<String>, limit: usize) -> BoxFutureResult<McpRulesOutput>;
    fn rules_summary(&self) -> BoxFutureResult<McpRulesSummaryOutput>;
    fn logs(
        &self,
        source: Option<crate::domain::LogSource>,
        level: Option<String>,
        limit: usize,
    ) -> BoxFutureResult<McpLogsOutput>;
    fn doctor(&self) -> BoxFutureResult<McpDoctorOutput>;
    fn tailscale_status(&self) -> BoxFutureResult<McpTailscaleStatusOutput>;
    fn profiles(&self) -> BoxFutureResult<McpProfilesOutput>;
    fn delay_test(
        &self,
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpDelayTestOutput>;
    fn test_group_delay(
        &self,
        group: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpGroupDelayOutput>;
    fn explain_rule(&self, target: String) -> BoxFutureResult<McpExplainRuleOutput>;
    fn merge_preview(&self, yaml: String) -> BoxFutureResult<McpMergePreviewOutput>;
    fn run_diagnostics(&self) -> BoxFutureResult<McpDiagnosticsReportOutput>;
    fn set_mode(&self, auth: AuthContext, mode: RunMode) -> BoxFutureResult<McpSetModeOutput>;
    fn select_proxy(
        &self,
        auth: AuthContext,
        group: String,
        proxy: String,
    ) -> BoxFutureResult<McpSelectProxyOutput>;
    fn select_fastest_proxy(
        &self,
        auth: AuthContext,
        group: String,
        retest: bool,
    ) -> BoxFutureResult<McpSelectFastestProxyOutput>;
    fn close_connections(
        &self,
        auth: AuthContext,
        id: Option<String>,
        host: Option<String>,
    ) -> BoxFutureResult<McpCloseConnectionsOutput>;
    fn switch_profile(
        &self,
        auth: AuthContext,
        profile_id: Option<String>,
        name: Option<String>,
    ) -> BoxFutureResult<McpSwitchProfileOutput>;
    fn update_profile(
        &self,
        auth: AuthContext,
        profile_id: Option<String>,
    ) -> BoxFutureResult<McpUpdateProfileOutput>;
    fn add_rule(
        &self,
        auth: AuthContext,
        rule: String,
        dry_run: bool,
    ) -> BoxFutureResult<McpAddRuleOutput>;
    fn merge_apply(&self, auth: AuthContext, yaml: String) -> BoxFutureResult<McpMergeApplyOutput>;
    fn pipeline_get(
        &self,
        scope: String,
        profile_id: Option<String>,
    ) -> BoxFutureResult<McpPipelineGetOutput>;
    fn pipeline_upsert_step(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step: serde_json::Value,
        position: Option<usize>,
        expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput>;
    fn pipeline_remove_step(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step_id: String,
        expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput>;
    fn pipeline_reorder(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step_ids: Vec<String>,
        expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput>;
    fn pipeline_set_enabled(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
        expected_revision: Option<String>,
    ) -> BoxFutureResult<McpPipelineMutationOutput>;
    fn pipeline_preview(
        &self,
        scope: String,
        profile_id: Option<String>,
        pipeline_yaml: Option<String>,
        steps: Option<Vec<serde_json::Value>>,
    ) -> BoxFutureResult<McpPipelinePreviewOutput>;
    fn nodes_list(
        &self,
        source: String,
        profile_id: Option<String>,
        include_hidden: bool,
    ) -> BoxFutureResult<McpNodesListOutput>;
    fn node_upsert(
        &self,
        auth: AuthContext,
        input: McpNodeUpsertInput,
    ) -> BoxFutureResult<McpNodeUpsertOutput>;
    fn node_set_hidden(
        &self,
        auth: AuthContext,
        node_id: Option<String>,
        node_ref: Option<String>,
        hidden: bool,
        expected_revision: Option<u64>,
    ) -> BoxFutureResult<McpNodeSetHiddenOutput>;
    fn node_delete(
        &self,
        auth: AuthContext,
        node_id: String,
        expected_revision: Option<u64>,
        confirmed: bool,
    ) -> BoxFutureResult<McpNodeDeleteOutput>;
    fn node_probe_ip(
        &self,
        auth: AuthContext,
        input: McpNodeProbeIpInput,
    ) -> BoxFutureResult<McpNodeProbeIpOutput>;
    fn node_delay_test(
        &self,
        auth: AuthContext,
        input: McpNodeDelayTestInput,
    ) -> BoxFutureResult<McpNodeDelayTestOutput>;
    fn node_compare_routes(
        &self,
        auth: AuthContext,
        input: McpNodeCompareRoutesInput,
    ) -> BoxFutureResult<McpNodeCompareRoutesOutput>;
    fn get_network_test_config(&self) -> BoxFutureResult<McpNetworkTestConfigOutput>;
    fn update_network_test_config(
        &self,
        auth: AuthContext,
        input: McpUpdateNetworkTestConfigInput,
    ) -> BoxFutureResult<McpUpdateNetworkTestConfigOutput>;
    fn compose_profile(
        &self,
        auth: AuthContext,
        profile_id: Option<String>,
        name: String,
        recipe: crate::domain::ComposedRecipe,
        dry_run: bool,
    ) -> BoxFutureResult<McpComposeProfileOutput>;
    fn get_composition(
        &self,
        profile_id: Option<String>,
        name: Option<String>,
    ) -> BoxFutureResult<McpCompositionOutput>;
    fn regenerate_composed_profile(
        &self,
        auth: AuthContext,
        profile_id: String,
        dry_run: bool,
    ) -> BoxFutureResult<McpComposeProfileOutput>;
    fn rulesets_list(&self) -> BoxFutureResult<McpRuleSetsListOutput>;
    fn ruleset_upsert(
        &self,
        auth: AuthContext,
        input: McpRuleSetUpsertInput,
    ) -> BoxFutureResult<McpRuleSetUpsertOutput>;
    fn ruleset_delete(
        &self,
        auth: AuthContext,
        id: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpRuleSetDeleteOutput>;
    fn get_profile_detail(
        &self,
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
    ) -> BoxFutureResult<McpProfileDetailOutput>;
    fn get_global_layers(&self) -> BoxFutureResult<McpGlobalLayersOutput>;
    fn preview_profile_merged(
        &self,
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
    ) -> BoxFutureResult<McpMergedProfilePreviewOutput>;
    fn preview_script(
        &self,
        scope: String,
        profile_id: Option<String>,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpPreviewScriptOutput>;
    fn create_local_profile(
        &self,
        auth: AuthContext,
        name: String,
        yaml: String,
        activate: bool,
    ) -> BoxFutureResult<McpCreateLocalProfileOutput>;
    fn update_profile_yaml(
        &self,
        auth: AuthContext,
        profile_id: String,
        yaml: String,
        allow_remote_overwrite: bool,
    ) -> BoxFutureResult<McpUpdateProfileYamlOutput>;
    fn set_profile_script(
        &self,
        auth: AuthContext,
        profile_id: String,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput>;
    fn set_global_script(
        &self,
        auth: AuthContext,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput>;
    fn set_script_enabled(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput>;
    fn save_script_draft(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        script: String,
    ) -> BoxFutureResult<McpSetScriptOutput>;
    fn publish_script_draft(
        &self,
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        script: Option<String>,
        expected_revision: String,
    ) -> BoxFutureResult<McpSetScriptOutput>;
    fn update_profile_meta(
        &self,
        auth: AuthContext,
        profile_id: String,
        name: Option<String>,
        auto_update_enabled: Option<bool>,
        update_interval_minutes: Option<u64>,
    ) -> BoxFutureResult<McpUpdateProfileMetaOutput>;
    fn delete_profile(
        &self,
        auth: AuthContext,
        profile_id: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpDeleteProfileOutput>;
    fn update_network_settings(
        &self,
        auth: AuthContext,
        input: McpUpdateNetworkSettingsInput,
    ) -> BoxFutureResult<McpUpdateNetworkSettingsOutput>;
    fn revert_last_change(
        &self,
        auth: AuthContext,
        snapshot_id: Option<String>,
    ) -> BoxFutureResult<McpRevertChangeOutput>;
    fn get_system_proxy(&self) -> BoxFutureResult<McpSystemProxyOutput>;
    fn update_system_proxy(
        &self,
        auth: AuthContext,
        input: McpUpdateSystemProxyInput,
    ) -> BoxFutureResult<McpUpdateSystemProxyOutput>;
    fn get_automation(&self) -> BoxFutureResult<McpAutomationOutput>;
    fn update_automation(
        &self,
        auth: AuthContext,
        input: McpUpdateAutomationInput,
    ) -> BoxFutureResult<McpUpdateAutomationOutput>;
    fn revert_failover(
        &self,
        auth: AuthContext,
        event_id: String,
    ) -> BoxFutureResult<McpRevertFailoverOutput>;
    fn update_tailscale_settings(
        &self,
        auth: AuthContext,
        input: McpUpdateTailscaleSettingsInput,
    ) -> BoxFutureResult<McpUpdateTailscaleSettingsOutput>;
    fn get_app_settings(&self) -> BoxFutureResult<McpAppSettingsOutput>;
    fn update_app_settings(
        &self,
        auth: AuthContext,
        input: McpUpdateAppSettingsInput,
    ) -> BoxFutureResult<McpUpdateAppSettingsOutput>;
    fn check_app_update(&self) -> BoxFutureResult<McpAppUpdateStatusOutput>;
    fn update_geodata(
        &self,
        auth: AuthContext,
        kind: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpUpdateGeoDataOutput>;
    fn tap_read_instance(
        &self,
        auth: AuthContext,
        expected: Option<String>,
    ) -> BoxFutureResult<String>;
    fn tap_status(&self) -> BoxFutureResult<McpTapStatusOutput> {
        Box::pin(async {
            Ok(McpTapStatusOutput {
                instance_id: None,
                diagnosis: None,
                running: false,
                paused: false,
                proxy_addr: None,
                ca_trusted: None,
                core_version: None,
                diagnostics_capability: crate::tap::TapDiagnosticsCapability::Unknown,
                compatibility_hint: None,
                capture_count: 0,
                commit_seq: 0,
                scope_mode: "targeted".into(),
            })
        })
    }
    fn tap_list_flows(
        &self,
        _limit: usize,
        _cursor: Option<i64>,
        _host: Option<String>,
        _kind: Option<String>,
    ) -> BoxFutureResult<McpTapFlowsOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_wait_events(&self, args: TapWaitArgs) -> BoxFutureResult<TapWaitOutput>;
    fn tap_get_flow(&self, _id: i64) -> BoxFutureResult<McpTapFlowSummary> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_search_flows(
        &self,
        _host: String,
        _limit: usize,
        _cursor: Option<i64>,
    ) -> BoxFutureResult<McpTapFlowsOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_get_config(&self) -> BoxFutureResult<McpTapConfigOutput> {
        Box::pin(async {
            Ok(McpTapConfigOutput {
                running: false,
                paused: false,
                binary_available: false,
                proxy_addr: None,
                return_port: None,
                ca_trusted: None,
                scope_mode: "targeted".into(),
                upstream_mode: "mihomo_loopback".into(),
                domains: Vec::new(),
                processes: Vec::new(),
                bypass_hosts: Vec::new(),
                block_quic: true,
                storage_mb: crate::tap::TAP_STORAGE_DEFAULT_MB,
                loop_guard: crate::config::tap_loop_guard_clause(
                    crate::tap::TapUpstreamMode::MihomoLoopback,
                ),
                run_mode: "unknown".into(),
            })
        })
    }
    fn tap_update_scope(
        &self,
        _auth: AuthContext,
        _input: McpTapUpdateScopeInput,
    ) -> BoxFutureResult<McpTapUpdateScopeOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture configuration is unavailable",
            ))
        })
    }
    fn tap_control(
        &self,
        _auth: AuthContext,
        _args: TapControlArgs,
    ) -> BoxFutureResult<McpTapControlOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_inspect_flow(
        &self,
        _args: TapInspectFlowArgs,
    ) -> BoxFutureResult<McpTapInspectFlowOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_get_rules(&self) -> BoxFutureResult<McpTapRulesetOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_update_rules(
        &self,
        _auth: AuthContext,
        _input: McpTapUpdateRulesInput,
    ) -> BoxFutureResult<McpTapUpdateRulesOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
    fn tap_compose(
        &self,
        _auth: AuthContext,
        _input: McpTapComposeInput,
    ) -> BoxFutureResult<McpTapComposeOutput> {
        Box::pin(async {
            Err(AppError::new(
                crate::domain::ErrorCode::Conflict,
                "MitM capture is not running",
            ))
        })
    }
}

pub fn sanitize_tap_content_type(raw: &str) -> String {
    let main = raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match main.as_str() {
        "application/json"
        | "application/x-ndjson"
        | "application/ndjson"
        | "application/jsonl"
        | "application/xml"
        | "application/octet-stream"
        | "application/x-www-form-urlencoded"
        | "multipart/form-data"
        | "text/plain"
        | "text/html"
        | "text/css"
        | "text/event-stream"
        | "text/javascript"
        | "application/javascript"
        | "image/png"
        | "image/jpeg"
        | "image/webp"
        | "image/gif"
        | "image/svg+xml"
        | "application/grpc"
        | "application/protobuf" => main,
        _ => String::new(),
    }
}

fn sanitize_tap_host(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_userinfo = trimmed.rsplit('@').next().unwrap_or(trimmed);
    let authority = without_userinfo.split(['/', '?', '#']).next().unwrap_or("");
    if authority.starts_with('[') {
        if let Some(end) = authority.find(']') {
            return authority[..=end].to_ascii_lowercase();
        }
        return String::new();
    }
    authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn sanitize_tap_method(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" | "TRACE" | "CONNECT" => {
            upper
        }
        _ => "OTHER".into(),
    }
}

fn sanitize_tap_scheme(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "http" | "https" | "ws" | "wss" => lower,
        _ => String::new(),
    }
}

pub fn sanitize_tap_flow_summary(flow: &crate::tap::TapFlowSummary) -> McpTapFlowSummary {
    McpTapFlowSummary {
        upstream_protocol: None,
        error: None,
        diagnostics: flow.diagnostics.clone(),
        id: flow.id,
        commit_seq: flow.commit_seq,
        method: sanitize_tap_method(&flow.method),
        scheme: sanitize_tap_scheme(&flow.scheme),
        host: sanitize_tap_host(&flow.host),
        status: flow.status,
        protocol: flow.protocol.trim().chars().take(32).collect(),
        content_type: sanitize_tap_content_type(&flow.content_type),
        req_size: flow.req_size,
        res_size: flow.res_size,
        duration_ms: flow.duration_ms,
        is_sse: flow.is_sse,
        sse_event_count: flow.sse_event_count,
        is_websocket: flow.is_websocket,
        ws_frame_count: flow.ws_frame_count,
        created_at: flow.created_at.clone(),
    }
}

const REDACTED_MARKER: &str = "[REDACTED]";
pub const MAX_TAP_INSPECT_SSE_EVENTS: usize = 50;
pub const MAX_TAP_INSPECT_WS_FRAMES: usize = 50;
const MAX_TAP_INSPECT_EVENT_BYTES: usize = 4_096;
const MAX_TAP_INSPECT_ERROR_BYTES: usize = 256;

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "api_key",
    "apikey",
    "key",
    "secret",
    "auth",
    "authorization",
    "sig",
    "signature",
    "x-amz-signature",
    "x-amz-credential",
    "x-amz-security-token",
    "x-goog-signature",
    "cookie",
    "session",
    "sessionid",
    "sid",
    "password",
    "passwd",
    "pwd",
    "jwt",
    "bearer",
    "code",
    "ticket",
];

const SENSITIVE_QUERY_SUBSTRINGS: &[&str] = &[
    "token", "secret", "sig", "auth", "key", "cookie", "session", "passwd", "password",
];

const SENSITIVE_HEADER_SUBSTRINGS: &[&str] = &[
    "cookie",
    "authorization",
    "token",
    "secret",
    "api-key",
    "apikey",
    "session",
    "csrf",
    "xsrf",
    "passwd",
    "password",
    "x-signature",
];

const URL_BEARING_HEADERS: &[&str] = &[
    "referer",
    "referrer",
    "location",
    "origin",
    "x-original-url",
    "x-rewrite-url",
    "content-location",
];

const SENSITIVE_JSON_KEY_SUBSTRINGS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "cookie",
    "session",
    "authorization",
    "private_key",
    "credential",
];

fn is_sensitive_query_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_QUERY_KEYS.contains(&lower.as_str())
        || SENSITIVE_QUERY_SUBSTRINGS
            .iter()
            .any(|needle| lower.contains(needle))
}

fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SENSITIVE_HEADER_SUBSTRINGS
        .iter()
        .any(|needle| lower.contains(needle))
}

fn is_url_bearing_header(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    URL_BEARING_HEADERS.contains(&lower.as_str())
}

fn is_sensitive_json_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_JSON_KEY_SUBSTRINGS
        .iter()
        .any(|needle| lower.contains(needle))
}

fn sanitize_url_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let (authority, path_and_query) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, ""),
        };
        let safe_authority = match authority.rsplit_once('@') {
            Some((_, host_port)) => format!("{REDACTED_MARKER}@{host_port}"),
            None => authority.to_owned(),
        };
        let safe_tail = sanitize_tap_path_and_query(path_and_query);
        format!("{scheme}://{safe_authority}{safe_tail}")
    } else {
        sanitize_tap_path_and_query(trimmed)
    }
}

fn scrub_auth_scheme_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let matched_scheme = ["Bearer ", "Basic "]
            .iter()
            .find(|scheme| {
                let len = scheme.len();
                idx + len <= bytes.len()
                    && bytes[idx..idx + len].eq_ignore_ascii_case(scheme.as_bytes())
                    && (idx == 0
                        || !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_')
            })
            .copied();
        if let Some(scheme) = matched_scheme {
            let prefix_end = idx + scheme.len();
            out.push_str(&input[idx..prefix_end]);
            let mut end = prefix_end;
            while end < bytes.len()
                && !bytes[end].is_ascii_whitespace()
                && !matches!(
                    bytes[end],
                    b'"' | b'\'' | b',' | b';' | b'}' | b']' | b')' | b'&'
                )
            {
                end += 1;
            }
            if end > prefix_end {
                out.push_str(REDACTED_MARKER);
            }
            idx = end;
        } else {
            let ch = input[idx..].chars().next().unwrap();
            out.push(ch);
            idx += ch.len_utf8();
        }
    }
    out
}

fn scrub_json_like_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'"' {
            let key_start = idx + 1;
            let mut key_end = key_start;
            while key_end < bytes.len() && bytes[key_end] != b'"' {
                if bytes[key_end] == b'\\' && key_end + 1 < bytes.len() {
                    key_end += 2;
                } else {
                    key_end += 1;
                }
            }
            if key_end < bytes.len() && bytes[key_end] == b'"' {
                let key = &input[key_start..key_end];
                let mut cursor = key_end + 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && bytes[cursor] == b':' && is_sensitive_json_key(key) {
                    cursor += 1;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if cursor < bytes.len() && bytes[cursor] == b'"' {
                        out.push_str(&input[idx..=cursor]);
                        out.push_str(REDACTED_MARKER);
                        let mut val_end = cursor + 1;
                        while val_end < bytes.len() && bytes[val_end] != b'"' {
                            if bytes[val_end] == b'\\' && val_end + 1 < bytes.len() {
                                val_end += 2;
                            } else {
                                val_end += 1;
                            }
                        }
                        if val_end < bytes.len() && bytes[val_end] == b'"' {
                            out.push('"');
                            idx = val_end + 1;
                        } else {
                            idx = bytes.len();
                        }
                        continue;
                    }
                }
            }
        }
        let ch = input[idx..].chars().next().unwrap();
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

fn scrub_kv_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let at_boundary = idx == 0
            || bytes[idx - 1].is_ascii_whitespace()
            || matches!(
                bytes[idx - 1],
                b'&' | b'?' | b';' | b',' | b'(' | b'[' | b'"' | b'\''
            );
        if at_boundary && (bytes[idx].is_ascii_alphabetic() || bytes[idx] == b'_') {
            let mut key_end = idx;
            while key_end < bytes.len()
                && (bytes[key_end].is_ascii_alphanumeric()
                    || matches!(bytes[key_end], b'_' | b'-' | b'.'))
            {
                key_end += 1;
            }
            if key_end < bytes.len() && bytes[key_end] == b'=' {
                let key = &input[idx..key_end];
                if is_sensitive_query_key(key) {
                    out.push_str(key);
                    out.push('=');
                    let mut val_end = key_end + 1;
                    while val_end < bytes.len()
                        && !bytes[val_end].is_ascii_whitespace()
                        && !matches!(
                            bytes[val_end],
                            b'&' | b';' | b'"' | b'\'' | b'#' | b')' | b']' | b'}' | b','
                        )
                    {
                        val_end += 1;
                    }
                    if val_end > key_end + 1 {
                        out.push_str(REDACTED_MARKER);
                    }
                    idx = val_end;
                    continue;
                }
            }
        }
        let ch = input[idx..].chars().next().unwrap();
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

pub fn scrub_inline_secrets(raw: &str) -> String {
    let step1 = scrub_auth_scheme_tokens(raw);
    let step2 = scrub_json_like_secrets(&step1);
    scrub_kv_secrets(&step2)
}

pub fn sanitize_tap_error_text(raw: &str) -> String {
    let mut tokens = Vec::new();
    for token in raw.split_whitespace() {
        if token.contains("://") {
            tokens.push(sanitize_url_string(token));
        } else {
            tokens.push(token.to_owned());
        }
    }
    let joined = tokens.join(" ");
    let scrubbed = scrub_inline_secrets(&joined);
    truncate_utf8_bytes(&scrubbed, MAX_TAP_INSPECT_ERROR_BYTES).0
}

pub fn sanitize_tap_path_and_query(raw_path: &str) -> String {
    let without_fragment = raw_path.split('#').next().unwrap_or("");
    let Some((path_only, query)) = without_fragment.split_once('?') else {
        return without_fragment.to_owned();
    };
    if query.is_empty() {
        return path_only.to_owned();
    }
    let mut sanitized_pairs = Vec::new();
    for segment in query.split('&') {
        if segment.is_empty() {
            continue;
        }
        match segment.split_once('=') {
            Some((raw_key, raw_val)) => {
                let decoded_key = url::form_urlencoded::parse(raw_key.as_bytes())
                    .next()
                    .map(|(k, _)| k.into_owned())
                    .unwrap_or_else(|| raw_key.to_owned());
                if is_sensitive_query_key(&decoded_key) || is_sensitive_query_key(raw_key) {
                    sanitized_pairs.push(format!("{raw_key}={REDACTED_MARKER}"));
                } else {
                    sanitized_pairs.push(format!("{raw_key}={}", scrub_inline_secrets(raw_val)));
                }
            }
            None => {
                sanitized_pairs.push(segment.to_owned());
            }
        }
    }
    if sanitized_pairs.is_empty() {
        path_only.to_owned()
    } else {
        format!("{path_only}?{}", sanitized_pairs.join("&"))
    }
}

pub fn sanitize_tap_headers(
    headers: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, Vec<String>> {
    headers
        .iter()
        .map(|(name, values)| {
            if is_sensitive_header_name(name) {
                (name.clone(), vec![REDACTED_MARKER.to_owned()])
            } else if is_url_bearing_header(name) {
                (
                    name.clone(),
                    values
                        .iter()
                        .map(|value| sanitize_url_string(value))
                        .collect(),
                )
            } else {
                (
                    name.clone(),
                    values
                        .iter()
                        .map(|value| scrub_inline_secrets(value))
                        .collect(),
                )
            }
        })
        .collect()
}

pub fn sanitize_tap_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, val) in map.iter_mut() {
                if is_sensitive_json_key(key) {
                    *val = serde_json::Value::String(REDACTED_MARKER.to_owned());
                } else {
                    sanitize_tap_json_value(val);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                sanitize_tap_json_value(item);
            }
        }
        _ => {}
    }
}

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_owned(), false);
    }
    let mut end = max_bytes.min(input.len());
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (input[..end].to_owned(), true)
}

fn is_text_like_content_type(raw: &str) -> bool {
    let main = raw
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if main.is_empty() {
        return true;
    }
    main.starts_with("text/")
        || main == "application/json"
        || main.ends_with("+json")
        || main == "application/xml"
        || main.ends_with("+xml")
        || main == "application/javascript"
        || main == "application/x-javascript"
        || main == "application/x-www-form-urlencoded"
        || main == "application/graphql"
        || main == "application/yaml"
        || main == "application/x-yaml"
}

fn extract_content_type(headers: &BTreeMap<String, Vec<String>>, fallback: &str) -> String {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, values)| values.first())
        .map(String::as_str)
        .unwrap_or(fallback)
        .to_owned()
}

fn sanitize_text_payload(raw: &str, max_bytes: usize) -> (String, bool) {
    let trimmed = raw.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(trimmed)
    {
        sanitize_tap_json_value(&mut parsed);
        if let Ok(compact) = serde_json::to_string(&parsed) {
            let scrubbed = scrub_inline_secrets(&compact);
            return truncate_utf8_bytes(&scrubbed, max_bytes);
        }
    }
    let scrubbed = scrub_inline_secrets(raw);
    truncate_utf8_bytes(&scrubbed, max_bytes)
}

pub fn sanitize_tap_body(
    chunk: &crate::tap::TapBodyChunk,
    captured_size: i64,
    content_type: &str,
    max_body_bytes: usize,
) -> McpTapSanitizedBody {
    let is_text = chunk.encoding.eq_ignore_ascii_case("utf-8")
        && !chunk.data.contains('\0')
        && is_text_like_content_type(content_type);
    if !is_text {
        return McpTapSanitizedBody {
            binary: true,
            captured_size,
            truncated: chunk.truncated || chunk.has_more,
            text: None,
        };
    }
    let (text, trimmed) =
        if (chunk.truncated || chunk.has_more) && chunk.data.trim_start().starts_with(['{', '[']) {
            (REDACTED_MARKER.into(), true)
        } else {
            sanitize_text_payload(&chunk.data, max_body_bytes)
        };
    McpTapSanitizedBody {
        binary: false,
        captured_size,
        truncated: trimmed || chunk.truncated || chunk.has_more,
        text: Some(text),
    }
}

pub fn sanitize_tap_flow_inspection(
    detail: &crate::tap::TapFlowDetail,
    request_body_chunk: Option<&crate::tap::TapBodyChunk>,
    response_body_chunk: Option<&crate::tap::TapBodyChunk>,
    ws_frames: Option<&[crate::tap::TapWsFrame]>,
    max_body_bytes: usize,
    include_sse: bool,
    include_ws: bool,
) -> McpTapInspectFlowOutput {
    let scheme = sanitize_tap_scheme(&detail.summary.scheme);
    let host = sanitize_tap_host(&detail.summary.host);
    let path = sanitize_tap_path_and_query(&detail.summary.path);
    let url = if scheme.is_empty() || host.is_empty() {
        path.clone()
    } else if path.is_empty() || path.starts_with('/') {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{host}/{path}")
    };

    let req_ct = extract_content_type(&detail.request_headers, "");
    let res_ct = extract_content_type(&detail.response_headers, &detail.summary.content_type);
    let request_body = request_body_chunk.map(|chunk| {
        sanitize_tap_body(
            chunk,
            detail.request_body.captured_size,
            &req_ct,
            max_body_bytes,
        )
    });
    let response_body = response_body_chunk.map(|chunk| {
        sanitize_tap_body(
            chunk,
            detail.response_body.captured_size,
            &res_ct,
            max_body_bytes,
        )
    });

    let event_budget = max_body_bytes.min(MAX_TAP_INSPECT_EVENT_BYTES);
    let sse_events = if include_sse {
        detail
            .sse_events
            .iter()
            .take(MAX_TAP_INSPECT_SSE_EVENTS)
            .map(|event| {
                let (data, trimmed) = if event.truncated {
                    (REDACTED_MARKER.into(), true)
                } else {
                    sanitize_text_payload(&event.data, event_budget)
                };
                McpTapSanitizedSseEvent {
                    offset_ms: event.offset_ms,
                    event: scrub_inline_secrets(&event.event),
                    id: event.id.as_deref().map(scrub_inline_secrets),
                    data,
                    truncated: event.truncated || trimmed,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let sse_truncated = detail.summary.diagnostics.sse_truncated
        || (include_sse && detail.sse_events.len() > MAX_TAP_INSPECT_SSE_EVENTS);

    let sanitized_ws_frames = if include_ws {
        ws_frames
            .unwrap_or(&[])
            .iter()
            .take(MAX_TAP_INSPECT_WS_FRAMES)
            .map(|frame| {
                let is_binary = frame.opcode.eq_ignore_ascii_case("binary")
                    || !(frame.encoding.eq_ignore_ascii_case("utf-8")
                        || frame.encoding.eq_ignore_ascii_case("utf8"))
                    || frame.payload_preview.contains('\0');
                if is_binary {
                    McpTapSanitizedWsFrame {
                        seq: frame.seq,
                        direction: frame.direction.clone(),
                        opcode: frame.opcode.clone(),
                        size: frame.size,
                        offset_ms: frame.offset_ms,
                        binary: true,
                        payload_preview: None,
                        truncated: frame.truncated,
                    }
                } else {
                    let (preview, trimmed) = if frame.truncated {
                        (REDACTED_MARKER.into(), true)
                    } else {
                        sanitize_text_payload(&frame.payload_preview, event_budget)
                    };
                    McpTapSanitizedWsFrame {
                        seq: frame.seq,
                        direction: frame.direction.clone(),
                        opcode: frame.opcode.clone(),
                        size: frame.size,
                        offset_ms: frame.offset_ms,
                        binary: false,
                        payload_preview: Some(preview),
                        truncated: frame.truncated || trimmed,
                    }
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let ws_truncated = detail.summary.diagnostics.ws_truncated
        || (include_ws && ws_frames.is_some_and(|frames| frames.len() > MAX_TAP_INSPECT_WS_FRAMES));

    McpTapInspectFlowOutput {
        request_trailers: sanitize_tap_headers(&detail.request_trailers),
        response_trailers: sanitize_tap_headers(&detail.response_trailers),
        available: None,
        sections: Default::default(),
        query: None,
        id: detail.summary.id,
        commit_seq: detail.summary.commit_seq,
        method: sanitize_tap_method(&detail.summary.method),
        scheme,
        host,
        path,
        url,
        status: detail.summary.status,
        protocol: detail.summary.protocol.trim().chars().take(32).collect(),
        content_type: sanitize_tap_content_type(&detail.summary.content_type),
        req_size: detail.summary.req_size,
        res_size: detail.summary.res_size,
        duration_ms: detail.summary.duration_ms,
        diagnostics: crate::tap::TapDiagnostics {
            sse_truncated,
            ws_truncated,
            ..detail.summary.diagnostics.clone()
        },
        upstream_protocol: detail.upstream_protocol.clone(),
        error: detail
            .error
            .as_deref()
            .map(sanitize_tap_error_text)
            .filter(|value| !value.is_empty()),
        created_at: detail.summary.created_at.clone(),
        request_headers: sanitize_tap_headers(&detail.request_headers),
        response_headers: sanitize_tap_headers(&detail.response_headers),
        request_body,
        response_body,
        is_sse: detail.summary.is_sse,
        sse_event_count: detail.summary.sse_event_count,
        sse_events,
        is_websocket: detail.summary.is_websocket,
        ws_frame_count: detail.summary.ws_frame_count,
        ws_frames: sanitized_ws_frames,
    }
}

pub fn summarize_report_for_mcp(
    report: &crate::optimization::Report,
) -> McpDiagnosticsReportOutput {
    let local_summary = crate::optimization::summarize_local(report);
    let all_local_passed = local_summary
        .as_ref()
        .is_some_and(|summary| summary.all_local_passed);
    let mut suggestions = Vec::new();
    if let Some(summary) = &local_summary {
        for issue in &summary.issues {
            match issue {
                crate::optimization::LocalIssue::NoProfile => {
                    suggestions.push("未启用订阅配置，请先在 Verge 中选择或导入配置。".into());
                }
                crate::optimization::LocalIssue::CoreUnreachable => {
                    suggestions
                        .push("Mihomo 内核不可达，请检查内核运行状态或查看近期错误日志。".into());
                }
                crate::optimization::LocalIssue::SystemProxyMismatch => {
                    suggestions.push(
                        "系统代理配置与预期不一致，建议在 Verge 界面中重新核对系统代理状态。"
                            .into(),
                    );
                }
                crate::optimization::LocalIssue::TunDisconnected => {
                    suggestions.push(
                        "TUN 虚拟网卡未连接，建议检查 Verge Helper 或切换回系统代理模式。".into(),
                    );
                }
                crate::optimization::LocalIssue::HelperUnavailable { detail } => {
                    suggestions.push(format!(
                        "特权 Helper 不可用（{detail}），请在设置中检查 Helper 状态。"
                    ));
                }
                crate::optimization::LocalIssue::ConfigAudit { detail } => {
                    suggestions.push(format!("静态配置体检发现风险项：{detail}。"));
                }
                crate::optimization::LocalIssue::RecentErrors { count } => {
                    suggestions.push(format!(
                        "近期出现 {count} 条网络错误日志，建议查看日志并测试当前节点延迟。"
                    ));
                }
            }
        }
        if let Some(probes) = summary.probes
            && probes.failed > 0
            && probes.passed == 0
        {
            suggestions.push(
                "当前节点连通性探测全部失败，建议对代理组批量测速并切换到延迟最低的可用节点。"
                    .into(),
            );
        }
    }
    if suggestions.is_empty() && all_local_passed {
        suggestions.push("本地代理内核、配置与探测状态正常。".into());
    }
    McpDiagnosticsReportOutput {
        report_id: report.id,
        captured_at: report.captured_at,
        completed_at: report.completed_at,
        partial: report.partial,
        all_local_passed,
        findings: report
            .findings
            .iter()
            .map(|finding| McpDoctorFinding {
                code: finding.code.clone(),
                severity: format!("{:?}", finding.severity).to_ascii_lowercase(),
                detail: finding.detail.clone(),
            })
            .collect(),
        measurements: report
            .measurements
            .iter()
            .map(|measurement| McpDoctorMeasurement {
                node: measurement.node.clone(),
                target: measurement.target,
                delay_ms: measurement.delay_ms,
                captured_at: measurement.captured_at,
            })
            .collect(),
        suggestions,
    }
}

pub fn build_rules_summary(rules: &[crate::domain::RuleEntry]) -> McpRulesSummaryOutput {
    let mut by_type = std::collections::HashMap::<String, usize>::new();
    let mut by_target = std::collections::HashMap::<String, usize>::new();
    for rule in rules {
        *by_type.entry(rule.kind.clone()).or_default() += 1;
        *by_target.entry(rule.proxy.clone()).or_default() += 1;
    }
    let mut type_buckets: Vec<_> = by_type
        .into_iter()
        .map(|(name, count)| McpRuleCountBucket { name, count })
        .collect();
    type_buckets.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    type_buckets.truncate(16);

    let mut target_buckets: Vec<_> = by_target
        .into_iter()
        .map(|(name, count)| McpRuleCountBucket { name, count })
        .collect();
    target_buckets.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    target_buckets.truncate(16);

    let top_rules = rules
        .iter()
        .take(30)
        .map(|rule| McpRuleItem {
            kind: rule.kind.clone(),
            payload: rule.payload.clone(),
            proxy: rule.proxy.clone(),
        })
        .collect();
    McpRulesSummaryOutput {
        total_rules: rules.len(),
        by_type: type_buckets,
        by_target: target_buckets,
        top_rules,
    }
}

#[cfg(test)]
mod tap_sanitize_tests {
    use super::*;
    use crate::tap::{TapFlowSummary, TapRuleHit};

    #[test]
    fn sanitize_tap_flow_strips_secrets_and_parameters() {
        let raw = TapFlowSummary {
            diagnostics: Default::default(),
            id: 42,
            commit_seq: 99,
            method: "post".into(),
            scheme: "HTTPS".into(),
            host: "secret:pass@API.Example.com:443/v1?token=abc".into(),
            path: "/v1/chat?api_key=sk-secret".into(),
            status: 200,
            protocol: "HTTP/2.0".into(),
            content_type: "Application/JSON; charset=utf-8; boundary=secret".into(),
            req_size: 120,
            res_size: 512,
            duration_ms: 85,
            is_websocket: false,
            ws_frame_count: 0,
            is_sse: true,
            sse_event_count: 7,
            matched_rules: vec![TapRuleHit {
                group: "default".into(),
                action: "resHeaders://x-secret=1".into(),
                line: Some(1),
            }],
            created_at: "2026-12-25T00:00:00Z".into(),
        };
        let sanitized = sanitize_tap_flow_summary(&raw);
        assert_eq!(sanitized.id, 42);
        assert_eq!(sanitized.commit_seq, 99);
        assert_eq!(sanitized.method, "POST");
        assert_eq!(sanitized.scheme, "https");
        assert_eq!(sanitized.host, "api.example.com");
        assert_eq!(sanitized.content_type, "application/json");
        assert!(sanitized.is_sse);
        assert_eq!(sanitized.sse_event_count, 7);
        let encoded = serde_json::to_string(&sanitized).unwrap();
        assert!(!encoded.contains("sk-secret"));
        assert!(!encoded.contains("boundary=secret"));
        assert!(!encoded.contains("secret:pass"));
        assert!(!encoded.contains("x-secret"));
    }

    #[test]
    fn sanitize_tap_content_type_rejects_unknown_types() {
        assert_eq!(
            sanitize_tap_content_type("text/event-stream; charset=utf-8"),
            "text/event-stream"
        );
        assert_eq!(sanitize_tap_content_type("application/x-custom-secret"), "");
    }

    #[test]
    fn sanitize_tap_inspect_flow_redacts_query_headers_deep_json_and_binary_bodies() {
        use crate::tap::{TapBodyChunk, TapBodyRef, TapFlowDetail, TapSseEvent, TapWsFrame};

        let detail = TapFlowDetail {
            summary: TapFlowSummary {
                diagnostics: Default::default(),
                id: 7,
                commit_seq: 19,
                method: "POST".into(),
                scheme: "https".into(),
                host: "shop.example.com:443".into(),
                path:
                    "/api/order?page=1&token=tok_123&api_key=sk_live&sig=deadbeef&filter=open#frag"
                        .into(),
                status: 200,
                protocol: "HTTP/2.0".into(),
                content_type: "application/json; charset=utf-8".into(),
                req_size: 256,
                res_size: 512,
                duration_ms: 42,
                is_websocket: true,
                ws_frame_count: 2,
                is_sse: true,
                sse_event_count: 1,
                matched_rules: vec![],
                created_at: "2026-12-25T10:00:00Z".into(),
            },
            request_headers: BTreeMap::from([
                ("Authorization".into(), vec!["Bearer real-jwt".into()]),
                ("Cookie".into(), vec!["sid=secret-cookie".into()]),
                ("X-CSRF-Token".into(), vec!["csrf-123".into()]),
                ("X-Api-Key".into(), vec!["key-456".into()]),
                ("X-Signature".into(), vec!["sig-789".into()]),
                ("Content-Type".into(), vec!["application/json".into()]),
                ("User-Agent".into(), vec!["verge-test/1.0".into()]),
            ]),
            response_headers: BTreeMap::from([
                ("Set-Cookie".into(), vec!["session=abc; HttpOnly".into()]),
                ("X-Session-Id".into(), vec!["sess-999".into()]),
                ("Content-Type".into(), vec!["application/json".into()]),
            ]),
            request_body: TapBodyRef {
                captured_size: 120,
                truncated: false,
            },
            response_body: TapBodyRef {
                captured_size: 400,
                truncated: false,
            },
            sse_events: vec![TapSseEvent {
                truncated: false,
                offset_ms: 10,
                event: "message".into(),
                id: Some("1".into()),
                data: r#"{"delta":"hello","access_token":"sse-secret"}"#.into(),
            }],
            ..TapFlowDetail::default()
        };

        let req_chunk = TapBodyChunk {
            data: r#"{"user":"alice","nested":{"password":"p1","items":[{"api_key":"k1","private_key":"pk1","credential":"c1","ok":true}]}}"#.into(),
            encoding: "utf-8".into(),
            ..TapBodyChunk::default()
        };
        let res_chunk = TapBodyChunk {
            data: "你好世界".repeat(10),
            encoding: "utf-8".into(),
            ..TapBodyChunk::default()
        };
        let ws = vec![
            TapWsFrame {
                seq: 1,
                direction: "send".into(),
                opcode: "text".into(),
                size: 48,
                offset_ms: 5,
                payload_preview: r#"{"refresh_token":"ws-tok","msg":"ping"}"#.into(),
                encoding: "utf8".into(),
                truncated: false,
            },
            TapWsFrame {
                seq: 2,
                direction: "recv".into(),
                opcode: "binary".into(),
                size: 128,
                offset_ms: 15,
                payload_preview: "AAAA".into(),
                encoding: "base64".into(),
                truncated: false,
            },
        ];

        let inspected = sanitize_tap_flow_inspection(
            &detail,
            Some(&req_chunk),
            Some(&res_chunk),
            Some(&ws),
            16,
            true,
            true,
        );

        assert_eq!(
            inspected.path,
            "/api/order?page=1&token=[REDACTED]&api_key=[REDACTED]&sig=[REDACTED]&filter=open"
        );
        assert_eq!(
            inspected.url,
            "https://shop.example.com/api/order?page=1&token=[REDACTED]&api_key=[REDACTED]&sig=[REDACTED]&filter=open"
        );
        assert_eq!(
            inspected.request_headers.get("Authorization").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.request_headers.get("Cookie").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.request_headers.get("X-CSRF-Token").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.request_headers.get("X-Api-Key").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.request_headers.get("X-Signature").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.request_headers.get("User-Agent").unwrap(),
            &vec!["verge-test/1.0".to_owned()]
        );
        assert_eq!(
            inspected.response_headers.get("Set-Cookie").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );
        assert_eq!(
            inspected.response_headers.get("X-Session-Id").unwrap(),
            &vec!["[REDACTED]".to_owned()]
        );

        // Verify UTF-8 boundary truncation on multibyte Chinese response body.
        let res_body = inspected.response_body.as_ref().unwrap();
        assert!(!res_body.binary);
        assert!(res_body.truncated);
        assert!(res_body.text.as_ref().unwrap().len() <= 16);
        assert_eq!(res_body.text.as_deref(), Some("你好世界你"));

        // Verify full deep JSON redaction when budget is sufficient.
        let full = sanitize_tap_flow_inspection(
            &detail,
            Some(&req_chunk),
            None,
            Some(&ws),
            4096,
            true,
            true,
        );
        let req_text = full.request_body.unwrap().text.unwrap();
        assert!(!req_text.contains("p1"));
        assert!(!req_text.contains("k1"));
        assert!(!req_text.contains("pk1"));
        assert!(!req_text.contains("c1"));
        assert!(req_text.contains("\"user\":\"alice\""));
        assert!(req_text.contains("\"ok\":true"));
        assert!(req_text.contains("[REDACTED]"));

        // Verify SSE and WS redaction + binary WS omission.
        assert!(!full.sse_events[0].data.contains("sse-secret"));
        assert!(full.sse_events[0].data.contains("[REDACTED]"));
        assert!(!full.ws_frames[0].binary);
        assert!(
            !full.ws_frames[0]
                .payload_preview
                .as_ref()
                .unwrap()
                .contains("ws-tok")
        );
        assert!(
            full.ws_frames[0]
                .payload_preview
                .as_ref()
                .unwrap()
                .contains("[REDACTED]")
        );
        assert!(full.ws_frames[1].binary);
        assert!(full.ws_frames[1].payload_preview.is_none());

        // Verify binary body omits raw bytes.
        let bin_chunk = TapBodyChunk {
            data: "iVBORw0KGgo=".into(),
            encoding: "base64".into(),
            ..TapBodyChunk::default()
        };
        let bin_body = sanitize_tap_body(&bin_chunk, 2048, "image/png", 4096);
        assert!(bin_body.binary);
        assert_eq!(bin_body.captured_size, 2048);
        assert!(bin_body.text.is_none());
    }

    #[test]
    fn sanitize_tap_inspect_flow_scrubs_truncated_json_form_bearer_referer_signed_urls_and_errors()
    {
        use crate::tap::{TapBodyChunk, TapBodyRef, TapFlowDetail, TapSseEvent, TapWsFrame};

        let detail = TapFlowDetail {
            summary: TapFlowSummary {
                diagnostics: Default::default(),
 id: 8,
                commit_seq: 20,
                method: "POST".into(),
                scheme: "https".into(),
                host: "storage.example.com".into(),
                path: "/dl?X-Amz-Signature=aws999&X-Amz-Credential=AKIASECRET&X-Amz-Security-Token=sts777&X-Goog-Signature=gcp888&code=oauth123&ticket=st456&custom_sig=cs1&page=3".into(),
                status: 502,
                protocol: "HTTP/1.1".into(),
                content_type: "application/x-www-form-urlencoded".into(),
                is_websocket: true,
                ws_frame_count: 1,
                is_sse: true,
                sse_event_count: 1,
                ..TapFlowSummary::default()
            },
            request_headers: BTreeMap::from([
                (
                    "Referer".into(),
                    vec!["https://alice:pw@app.example.com/cb?sig=refsig&page=2".into()],
                ),
                (
                    "Content-Type".into(),
                    vec!["application/x-www-form-urlencoded".into()],
                ),
            ]),
            response_headers: BTreeMap::from([(
                "Location".into(),
                vec!["https://sso.example.com/done?access_token=loc_tok&ok=1".into()],
            )]),
            error: Some(
                "dial https://u:p@upstream.example.com/v1?token=errtok failed: Bearer err-jwt-999"
                    .into(),
            ),
            request_body: TapBodyRef {
                captured_size: 80,
                truncated: false,
            },
            response_body: TapBodyRef {
                captured_size: 80,
                truncated: true,
            },
            sse_events: vec![TapSseEvent {
                truncated: false,
                offset_ms: 5,
                event: "msg".into(),
                id: None,
                data: "auth header was Bearer sse-raw-jwt and Basic dXNlcjpwYXNz".into(),
            }],
            ..TapFlowDetail::default()
        };

        let form_req = TapBodyChunk {
            data: "user=alice&token=formtok&password=formpw&client_secret=formsec&page=2".into(),
            encoding: "utf-8".into(),
            ..TapBodyChunk::default()
        };
        let truncated_json_res = TapBodyChunk {
            data: r#"{"user":"alice","access_token":"trunc-secret-value"#.into(),
            encoding: "utf-8".into(),
            truncated: true,
            ..TapBodyChunk::default()
        };
        let ws = vec![TapWsFrame {
            seq: 1,
            direction: "send".into(),
            opcode: "text".into(),
            size: 64,
            offset_ms: 2,
            payload_preview: "Authorization: Bearer ws-raw-bearer token=ws-kv-tok".into(),
            encoding: "utf-8".into(),
            truncated: false,
        }];

        let inspected = sanitize_tap_flow_inspection(
            &detail,
            Some(&form_req),
            Some(&truncated_json_res),
            Some(&ws),
            4096,
            true,
            true,
        );

        let encoded = serde_json::to_string(&inspected).unwrap();
        for secret in [
            "aws999",
            "AKIASECRET",
            "sts777",
            "gcp888",
            "oauth123",
            "st456",
            "cs1",
            "alice:pw",
            "refsig",
            "loc_tok",
            "errtok",
            "err-jwt-999",
            "formtok",
            "formpw",
            "formsec",
            "trunc-secret-value",
            "sse-raw-jwt",
            "dXNlcjpwYXNz",
            "ws-raw-bearer",
            "ws-kv-tok",
        ] {
            assert!(
                !encoded.contains(secret),
                "sanitized flow leaked secret {secret:?} in: {encoded}"
            );
        }
        assert!(inspected.path.contains("page=3"));
        assert_eq!(
            inspected.request_headers.get("Referer").unwrap(),
            &vec!["https://[REDACTED]@app.example.com/cb?sig=[REDACTED]&page=2".to_owned()]
        );
        assert_eq!(
            inspected.response_headers.get("Location").unwrap(),
            &vec!["https://sso.example.com/done?access_token=[REDACTED]&ok=1".to_owned()]
        );
        assert!(
            inspected
                .request_body
                .as_ref()
                .unwrap()
                .text
                .as_deref()
                .unwrap()
                .contains("user=alice&token=[REDACTED]&password=[REDACTED]&client_secret=[REDACTED]&page=2")
        );
        assert!(
            inspected
                .response_body
                .as_ref()
                .unwrap()
                .text
                .as_deref()
                .unwrap()
                .contains("[REDACTED]")
        );
        assert!(
            inspected
                .error
                .as_deref()
                .unwrap()
                .contains("Bearer [REDACTED]")
        );
    }
}
