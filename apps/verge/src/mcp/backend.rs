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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum McpHelperStatus {
    NotInstalled,
    Ready { protocol_version: u32 },
    Incompatible { message: String },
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_diff: Option<McpMergePreviewOutput>,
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
    pub script_draft: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpGlobalLayersOutput {
    pub merge_yaml: String,
    pub merge_rule_count: usize,
    pub global_script_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_script_active: Option<String>,
    pub global_script_draft: String,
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
pub struct McpUpdateNetworkSettingsInput {
    pub mixed_port: Option<u16>,
    pub allow_lan: Option<bool>,
    pub ipv6: Option<bool>,
    pub unified_delay: Option<bool>,
    pub log_level: Option<String>,
    pub system_proxy_enabled: Option<bool>,
    pub tun_enabled: Option<bool>,
    pub dns_override_enabled: Option<bool>,
    pub dns_yaml: Option<String>,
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
pub struct McpUpdateSystemProxyInput {
    pub enabled: Option<bool>,
    pub host: Option<String>,
    pub bypass: Option<Vec<String>>,
    pub add_bypass: Option<Vec<String>>,
    pub remove_bypass: Option<Vec<String>>,
    pub use_default_bypass: Option<bool>,
    pub validate_bypass: Option<bool>,
    pub pac_mode: Option<bool>,
    pub pac_script: Option<String>,
    pub guard_enabled: Option<bool>,
    pub guard_interval_secs: Option<u64>,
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
pub struct McpUpdateAutomationInput {
    pub observe_enabled: Option<bool>,
    pub active_probes_enabled: Option<bool>,
    pub failover_policy: Option<McpFailoverPolicyPatch>,
    pub network_scenes: Option<Vec<McpNetworkScene>>,
    pub upsert_scene: Option<McpNetworkScene>,
    pub delete_scene_id: Option<String>,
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
pub struct McpUpdateTailscaleSettingsInput {
    pub enabled: Option<bool>,
    pub hostname: Option<String>,
    pub route_ips: Option<bool>,
    pub magic_dns: Option<bool>,
    pub subnets: Option<Vec<String>>,
    pub exit_node: Option<String>,
    pub clear_exit_node: Option<bool>,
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
    pub language: String,
    pub log_limit: u16,
    pub launch_at_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_hotkey: Option<String>,
    pub tailremote_targets: Vec<McpTailRemoteTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub data_directory: String,
    pub helper_status: McpHelperStatus,
    pub external_controller: McpExternalControllerSummary,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpUpdateAppSettingsInput {
    pub theme: Option<String>,
    pub language: Option<String>,
    pub log_limit: Option<u16>,
    pub global_hotkey: Option<String>,
    pub clear_global_hotkey: Option<bool>,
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapStatusOutput {
    pub running: bool,
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_addr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_trusted: Option<bool>,
    pub capture_count: i64,
    pub commit_seq: i64,
    pub scope_mode: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpTapFlowSummary {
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
    fn logs(&self, level: Option<String>, limit: usize) -> BoxFutureResult<McpLogsOutput>;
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
    fn tap_status(&self) -> BoxFutureResult<McpTapStatusOutput> {
        Box::pin(async {
            Ok(McpTapStatusOutput {
                running: false,
                paused: false,
                proxy_addr: None,
                ca_trusted: None,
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
}
