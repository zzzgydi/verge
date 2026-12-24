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
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct McpConnectionsOutput {
    pub upload_total: u64,
    pub download_total: u64,
    pub total_connections: usize,
    pub matched_connections: usize,
    pub connections: Vec<McpConnectionEntry>,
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
pub struct McpTailscaleStatusOutput {
    pub enabled: bool,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_node: Option<String>,
    pub dns_domains: Vec<String>,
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

pub trait McpBackend: Send + Sync + 'static {
    fn status(&self) -> BoxFutureResult<McpStatusOutput>;
    fn proxies(&self) -> BoxFutureResult<McpProxiesOutput>;
    fn connections(
        &self,
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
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
