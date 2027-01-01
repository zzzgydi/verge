use crate::mcp::backend::TapControlArgs;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, mpsc::Sender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use crate::{
    application::{ProfileFetcher as _, RuntimeControl as _, SystemProxyControl as _},
    cli::ops::{
        DEFAULT_DELAY_TIMEOUT_MS, DEFAULT_DELAY_URL, MAX_CONNECTIONS_LIMIT, MAX_DELAY_TIMEOUT_MS,
        MAX_RULES_LIMIT, MIN_DELAY_TIMEOUT_MS,
    },
    config::pipeline::PipelineConfig,
    domain::{
        AppCommand, AppCommandOutput, AppError, CommandActor, CommandApproval, CommandContext,
        CommandRisk, ErrorCode, GeoDataKind, GlobalHotkeySpec, HelperStatus, NetworkSceneAction,
        NetworkSceneMatch, NetworkSceneRule, NetworkSettings, Profile, ProfileId, ProfileSource,
        RunMode, RuntimeCommand, SystemProxyCommand, SystemProxySettings, SystemProxyState,
        TailRemoteTarget, TailscaleSettings, TailscaleStatus, ThemePreference, UpdatePolicy,
        explain_rule, parse_explain_target, parse_pin_rule_spec, tailremote_url,
        validate_network_scenes,
    },
    mcp::backend::{
        BoxFutureResult, McpActiveProfileSummary, McpAddRuleOutput, McpAppSettingsOutput,
        McpAppUpdateStatusOutput, McpAutoProxyStatus, McpAutomaticChecks, McpAutomationOutput,
        McpBackend, McpCloseConnectionsOutput, McpComposeProfileOutput, McpCompositionOutput,
        McpConnectionEntry, McpConnectionsOutput, McpCreateLocalProfileOutput,
        McpCustomIpFieldMapping, McpCustomIpProviderSummary, McpDelayTestOutput,
        McpDeleteProfileOutput, McpDesktopCapabilities, McpDiagnosticsReportOutput, McpDoctorOutput,
        McpExplainRuleOutput, McpExternalControllerSummary, McpFailoverEventSummary,
        McpFailoverPolicy, McpGlobalHotkeyStatus, McpGlobalLayersOutput, McpGroupDelayItem,
        McpGroupDelayOutput, McpHelperStatus,
        McpIpFamilyObservation, McpIpProviderPresetInfo, McpIpProviderSettingsSummary, McpLogItem,
        McpLogsOutput, McpMergeApplyOutput, McpMergeKeyChange, McpMergePreviewOutput,
        McpMergedProfilePreviewOutput, McpNetworkScene, McpNetworkSceneAction,
        McpNetworkSceneMatcher, McpNetworkSceneStatus, McpNetworkSettingsSummary,
        McpNetworkTestConfigOutput, McpNetworkTestSite, McpNodeCompareRoutesInput,
        McpNodeCompareRoutesOutput, McpNodeDelayResultItem, McpNodeDelayTestInput,
        McpNodeDelayTestOutput, McpNodeDeleteOutput, McpNodeMetricsSummary, McpNodePoolEntry,
        McpNodeProbeIpInput, McpNodeProbeIpOutput, McpNodeProbeResultItem, McpNodeReference,
        McpNodeRouteCompareItem, McpNodeSetHiddenOutput, McpNodeUpsertInput, McpNodeUpsertOutput,
        McpNodesListOutput,
        McpPipelineGetOutput, McpPipelineMutationOutput, McpPipelinePreviewOutput,
        McpPipelineWarning, McpPreviewScriptOutput, McpProfileDetailOutput, McpProfileSummary,
        McpProfilesOutput, McpProxiesOutput, McpProxyGroupSummary, McpProxyNodeSummary,
        McpProxyProtocolStatus, McpRevertChangeOutput, McpRevertFailoverOutput,
        McpRoutingTemplate, McpRuleItem, McpRuleSetDeleteOutput, McpRuleSetItem,
        McpRuleSetUpsertInput, McpRuleSetUpsertOutput, McpRuleSetsListOutput, McpRulesOutput,
        McpRulesSummaryOutput, McpRuntimeAuditSummary, McpScriptDiffSummary,
        McpSelectFastestProxyOutput, McpSelectProxyOutput, McpSetModeOutput, McpSetScriptOutput,
        McpStartupConfigQuarantine, McpStatusOutput, McpSwitchProfileOutput, McpSystemProxyOutput,
        McpSystemProxyServiceStatus, McpSystemProxySettingsSummary, McpSystemProxyStateSummary,
        McpTailRemoteTarget, McpTailscaleSettingsSummary, McpTailscaleStatusOutput,
        McpTapBreakpointRule, McpTapComposeInput, McpTapComposeOutput, McpTapConfigOutput,
        McpTapControlOutput, McpTapFlowSummary, McpTapFlowsOutput, McpTapInspectFlowOutput,
        McpTapOverriddenRule, McpTapRuleGroup, McpTapRulesetOutput, McpTapStatusOutput,
        McpTapUpdateRulesInput, McpTapUpdateRulesOutput, McpTapUpdateScopeInput,
        McpTapUpdateScopeOutput, McpTunFailureAlert, McpUpdateAppSettingsInput, McpUpdateAppSettingsOutput, McpUpdateAutomationInput,
        McpUpdateAutomationOutput, McpUpdateGeoDataOutput, McpUpdateNetworkSettingsInput,
        McpUpdateNetworkSettingsOutput, McpUpdateNetworkTestConfigInput,
        McpUpdateNetworkTestConfigOutput, McpUpdateProfileMetaOutput, McpUpdateProfileOutput,
        McpUpdateProfileYamlOutput, McpUpdateSystemProxyInput, McpUpdateSystemProxyOutput,
        McpUpdateTailscaleSettingsInput, McpUpdateTailscaleSettingsOutput, build_rules_summary,
        sanitize_tap_flow_inspection, sanitize_tap_flow_summary, summarize_report_for_mcp,
    },
    mcp::state::AuthContext,
    mcp::undo::McpUndoPayload,
    ui::UiRequest,
};

const DEFAULT_PROFILE_YAML_MAX_CHARS: usize = 65_536;
const MIN_PROFILE_YAML_MAX_CHARS: usize = 1_024;
const MAX_PROFILE_YAML_MAX_CHARS: usize = 262_144;
const MAX_DIFF_PREVIEW_BYTES: usize = 4_096;
const MAX_RULE_DIFF_SAMPLES: usize = 20;
const DEFAULT_REMOTE_UPDATE_INTERVAL_MINUTES: u64 = 1_440;
const MAX_REMOTE_UPDATE_INTERVAL_MINUTES: u64 = 43_200;

use super::{Backend, DaemonEvent, probe_tailscale, tray};

pub(super) enum DaemonMcpTask {
    Status(oneshot::Sender<Result<McpStatusOutput, AppError>>),
    Proxies(oneshot::Sender<Result<McpProxiesOutput, AppError>>),
    Connections {
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
        include_closed: bool,
        reply: oneshot::Sender<Result<McpConnectionsOutput, AppError>>,
    },
    Rules {
        query: Option<String>,
        limit: usize,
        reply: oneshot::Sender<Result<McpRulesOutput, AppError>>,
    },
    RulesSummary(oneshot::Sender<Result<McpRulesSummaryOutput, AppError>>),
    Logs {
        source: Option<crate::domain::LogSource>,
        level: Option<String>,
        limit: usize,
        reply: oneshot::Sender<Result<McpLogsOutput, AppError>>,
    },
    Doctor(oneshot::Sender<Result<McpDoctorOutput, AppError>>),
    TailscaleStatus(oneshot::Sender<Result<McpTailscaleStatusOutput, AppError>>),
    Profiles(oneshot::Sender<Result<McpProfilesOutput, AppError>>),
    DelayTest {
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
        reply: oneshot::Sender<Result<McpDelayTestOutput, AppError>>,
    },
    TestGroupDelay {
        group: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
        reply: oneshot::Sender<Result<McpGroupDelayOutput, AppError>>,
    },
    ExplainRule {
        target: String,
        reply: oneshot::Sender<Result<McpExplainRuleOutput, AppError>>,
    },
    MergePreview {
        yaml: String,
        reply: oneshot::Sender<Result<McpMergePreviewOutput, AppError>>,
    },
    RunDiagnostics(oneshot::Sender<Result<McpDiagnosticsReportOutput, AppError>>),
    SetMode {
        auth: AuthContext,
        mode: RunMode,
        reply: oneshot::Sender<Result<McpSetModeOutput, AppError>>,
    },
    SelectProxy {
        auth: AuthContext,
        group: String,
        proxy: String,
        reply: oneshot::Sender<Result<McpSelectProxyOutput, AppError>>,
    },
    SelectFastestProxy {
        auth: AuthContext,
        group: String,
        retest: bool,
        reply: oneshot::Sender<Result<McpSelectFastestProxyOutput, AppError>>,
    },
    CloseConnections {
        auth: AuthContext,
        id: Option<String>,
        host: Option<String>,
        reply: oneshot::Sender<Result<McpCloseConnectionsOutput, AppError>>,
    },
    SwitchProfile {
        auth: AuthContext,
        profile_id: Option<String>,
        name: Option<String>,
        reply: oneshot::Sender<Result<McpSwitchProfileOutput, AppError>>,
    },
    UpdateProfile {
        auth: AuthContext,
        profile_id: Option<String>,
        reply: oneshot::Sender<Result<McpUpdateProfileOutput, AppError>>,
    },
    AddRule {
        auth: AuthContext,
        rule: String,
        dry_run: bool,
        reply: oneshot::Sender<Result<McpAddRuleOutput, AppError>>,
    },
    MergeApply {
        auth: AuthContext,
        yaml: String,
        reply: oneshot::Sender<Result<McpMergeApplyOutput, AppError>>,
    },
    PipelineGet {
        scope: String,
        profile_id: Option<String>,
        reply: oneshot::Sender<Result<McpPipelineGetOutput, AppError>>,
    },
    PipelineUpsertStep {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step: serde_json::Value,
        position: Option<usize>,
        expected_revision: Option<String>,
        reply: oneshot::Sender<Result<McpPipelineMutationOutput, AppError>>,
    },
    PipelineRemoveStep {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step_id: String,
        expected_revision: Option<String>,
        reply: oneshot::Sender<Result<McpPipelineMutationOutput, AppError>>,
    },
    PipelineReorder {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        step_ids: Vec<String>,
        expected_revision: Option<String>,
        reply: oneshot::Sender<Result<McpPipelineMutationOutput, AppError>>,
    },
    PipelineSetEnabled {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
        expected_revision: Option<String>,
        reply: oneshot::Sender<Result<McpPipelineMutationOutput, AppError>>,
    },
    PipelinePreview {
        scope: String,
        profile_id: Option<String>,
        pipeline_yaml: Option<String>,
        steps: Option<Vec<serde_json::Value>>,
        reply: oneshot::Sender<Result<McpPipelinePreviewOutput, AppError>>,
    },
    NodesList {
        source: String,
        profile_id: Option<String>,
        include_hidden: bool,
        reply: oneshot::Sender<Result<McpNodesListOutput, AppError>>,
    },
    NodeUpsert {
        auth: AuthContext,
        input: McpNodeUpsertInput,
        reply: oneshot::Sender<Result<McpNodeUpsertOutput, AppError>>,
    },
    NodeSetHidden {
        auth: AuthContext,
        node_id: Option<String>,
        node_ref: Option<String>,
        hidden: bool,
        expected_revision: Option<u64>,
        reply: oneshot::Sender<Result<McpNodeSetHiddenOutput, AppError>>,
    },
    NodeDelete {
        auth: AuthContext,
        node_id: String,
        expected_revision: Option<u64>,
        confirmed: bool,
        reply: oneshot::Sender<Result<McpNodeDeleteOutput, AppError>>,
    },
    NodeProbeIp {
        auth: AuthContext,
        input: McpNodeProbeIpInput,
        reply: oneshot::Sender<Result<McpNodeProbeIpOutput, AppError>>,
    },
    NodeDelayTest {
        auth: AuthContext,
        input: McpNodeDelayTestInput,
        reply: oneshot::Sender<Result<McpNodeDelayTestOutput, AppError>>,
    },
    NodeCompareRoutes {
        auth: AuthContext,
        input: McpNodeCompareRoutesInput,
        reply: oneshot::Sender<Result<McpNodeCompareRoutesOutput, AppError>>,
    },
    GetNetworkTestConfig(oneshot::Sender<Result<McpNetworkTestConfigOutput, AppError>>),
    UpdateNetworkTestConfig {
        auth: AuthContext,
        input: McpUpdateNetworkTestConfigInput,
        reply: oneshot::Sender<Result<McpUpdateNetworkTestConfigOutput, AppError>>,
    },
    ComposeProfile {
        auth: AuthContext,
        profile_id: Option<String>,
        name: String,
        recipe: crate::domain::ComposedRecipe,
        dry_run: bool,
        reply: oneshot::Sender<Result<McpComposeProfileOutput, AppError>>,
    },
    GetComposition {
        profile_id: Option<String>,
        name: Option<String>,
        reply: oneshot::Sender<Result<McpCompositionOutput, AppError>>,
    },
    RegenerateComposedProfile {
        auth: AuthContext,
        profile_id: String,
        dry_run: bool,
        reply: oneshot::Sender<Result<McpComposeProfileOutput, AppError>>,
    },
    RuleSetsList(oneshot::Sender<Result<McpRuleSetsListOutput, AppError>>),
    RuleSetUpsert {
        auth: AuthContext,
        input: McpRuleSetUpsertInput,
        reply: oneshot::Sender<Result<McpRuleSetUpsertOutput, AppError>>,
    },
    RuleSetDelete {
        auth: AuthContext,
        id: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<McpRuleSetDeleteOutput, AppError>>,
    },
    GetProfileDetail {
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
        reply: oneshot::Sender<Result<McpProfileDetailOutput, AppError>>,
    },
    GetGlobalLayers(oneshot::Sender<Result<McpGlobalLayersOutput, AppError>>),
    PreviewProfileMerged {
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
        reply: oneshot::Sender<Result<McpMergedProfilePreviewOutput, AppError>>,
    },
    PreviewScript {
        scope: String,
        profile_id: Option<String>,
        script: String,
        enabled: bool,
        reply: oneshot::Sender<Result<McpPreviewScriptOutput, AppError>>,
    },
    CreateLocalProfile {
        auth: AuthContext,
        name: String,
        yaml: String,
        activate: bool,
        reply: oneshot::Sender<Result<McpCreateLocalProfileOutput, AppError>>,
    },
    UpdateProfileYaml {
        auth: AuthContext,
        profile_id: String,
        yaml: String,
        allow_remote_overwrite: bool,
        reply: oneshot::Sender<Result<McpUpdateProfileYamlOutput, AppError>>,
    },
    SetProfileScript {
        auth: AuthContext,
        profile_id: String,
        script: String,
        enabled: bool,
        reply: oneshot::Sender<Result<McpSetScriptOutput, AppError>>,
    },
    SetGlobalScript {
        auth: AuthContext,
        script: String,
        enabled: bool,
        reply: oneshot::Sender<Result<McpSetScriptOutput, AppError>>,
    },
    SetScriptEnabled {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        enabled: bool,
        reply: oneshot::Sender<Result<McpSetScriptOutput, AppError>>,
    },
    SaveScriptDraft {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        script: String,
        reply: oneshot::Sender<Result<McpSetScriptOutput, AppError>>,
    },
    PublishScriptDraft {
        auth: AuthContext,
        scope: String,
        profile_id: Option<String>,
        script: Option<String>,
        expected_revision: String,
        reply: oneshot::Sender<Result<McpSetScriptOutput, AppError>>,
    },
    UpdateProfileMeta {
        auth: AuthContext,
        profile_id: String,
        name: Option<String>,
        auto_update_enabled: Option<bool>,
        update_interval_minutes: Option<u64>,
        reply: oneshot::Sender<Result<McpUpdateProfileMetaOutput, AppError>>,
    },
    DeleteProfile {
        auth: AuthContext,
        profile_id: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<McpDeleteProfileOutput, AppError>>,
    },
    UpdateNetworkSettings {
        auth: AuthContext,
        input: McpUpdateNetworkSettingsInput,
        reply: oneshot::Sender<Result<McpUpdateNetworkSettingsOutput, AppError>>,
    },
    RevertLastChange {
        auth: AuthContext,
        snapshot_id: Option<String>,
        reply: oneshot::Sender<Result<McpRevertChangeOutput, AppError>>,
    },
    GetSystemProxy(oneshot::Sender<Result<McpSystemProxyOutput, AppError>>),
    UpdateSystemProxy {
        auth: AuthContext,
        input: McpUpdateSystemProxyInput,
        reply: oneshot::Sender<Result<McpUpdateSystemProxyOutput, AppError>>,
    },
    GetAutomation(oneshot::Sender<Result<McpAutomationOutput, AppError>>),
    UpdateAutomation {
        auth: AuthContext,
        input: McpUpdateAutomationInput,
        reply: oneshot::Sender<Result<McpUpdateAutomationOutput, AppError>>,
    },
    RevertFailover {
        auth: AuthContext,
        event_id: String,
        reply: oneshot::Sender<Result<McpRevertFailoverOutput, AppError>>,
    },
    UpdateTailscaleSettings {
        auth: AuthContext,
        input: McpUpdateTailscaleSettingsInput,
        reply: oneshot::Sender<Result<McpUpdateTailscaleSettingsOutput, AppError>>,
    },
    GetAppSettings(oneshot::Sender<Result<McpAppSettingsOutput, AppError>>),
    UpdateAppSettings {
        auth: AuthContext,
        input: McpUpdateAppSettingsInput,
        reply: oneshot::Sender<Result<McpUpdateAppSettingsOutput, AppError>>,
    },
    CheckAppUpdate(oneshot::Sender<Result<McpAppUpdateStatusOutput, AppError>>),
    UpdateGeoData {
        auth: AuthContext,
        kind: String,
        confirmed: bool,
        reply: oneshot::Sender<Result<McpUpdateGeoDataOutput, AppError>>,
    },
    TapReadInstance {
        auth: AuthContext,
        expected: Option<String>,
        reply: oneshot::Sender<Result<String, AppError>>,
    },
    TapStatus(oneshot::Sender<Result<McpTapStatusOutput, AppError>>),
    TapListFlows {
        limit: usize,
        cursor: Option<i64>,
        host: Option<String>,
        kind: Option<String>,
        reply: oneshot::Sender<Result<McpTapFlowsOutput, AppError>>,
    },
    TapWaitEndpoint(oneshot::Sender<Result<(String, String), AppError>>),
    TapGetFlow {
        id: i64,
        reply: oneshot::Sender<Result<McpTapFlowSummary, AppError>>,
    },
    TapGetConfig(oneshot::Sender<Result<McpTapConfigOutput, AppError>>),
    TapUpdateScope {
        auth: AuthContext,
        input: McpTapUpdateScopeInput,
        reply: oneshot::Sender<Result<McpTapUpdateScopeOutput, AppError>>,
    },
    TapControl {
        auth: AuthContext,
        args: TapControlArgs,
        reply: oneshot::Sender<Result<McpTapControlOutput, AppError>>,
    },
    TapInspectFlow {
        args: crate::mcp::backend::TapInspectFlowArgs,
        reply: oneshot::Sender<Result<McpTapInspectFlowOutput, AppError>>,
    },
    TapGetRules(oneshot::Sender<Result<McpTapRulesetOutput, AppError>>),
    TapUpdateRules {
        auth: AuthContext,
        input: McpTapUpdateRulesInput,
        reply: oneshot::Sender<Result<McpTapUpdateRulesOutput, AppError>>,
    },
    TapCompose {
        auth: AuthContext,
        input: McpTapComposeInput,
        reply: oneshot::Sender<Result<McpTapComposeOutput, AppError>>,
    },
}

pub(super) enum DaemonMcpCommit {
    SelectFastest {
        auth: AuthContext,
        group: String,
        selected_proxy: String,
        delay_ms: u32,
        retested: bool,
        candidates_considered: usize,
        reply: oneshot::Sender<Result<McpSelectFastestProxyOutput, AppError>>,
    },
    UpdateProfileYaml {
        auth: AuthContext,
        profile_id: ProfileId,
        profile_name: String,
        expected_instance_meta: Option<(u64, i64)>,
        result: Result<String, AppError>,
        reply: oneshot::Sender<Result<McpUpdateProfileOutput, AppError>>,
    },
    ApplyGeoData {
        auth: AuthContext,
        kind: GeoDataKind,
        kind_label: &'static str,
        asset: String,
        result: Result<(std::path::PathBuf, String), AppError>,
        reply: oneshot::Sender<Result<McpUpdateGeoDataOutput, AppError>>,
    },
    FinishSystemProxy {
        auth: AuthContext,
        settings: crate::config::FileSettingsStore,
        session: super::system_proxy::ProxySession,
        refreshed_services: Option<Vec<String>>,
        previous_settings: SystemProxySettings,
        previous_enabled: bool,
        is_high_impact: bool,
        changes_summary: Vec<String>,
        result: Result<McpSystemProxyStateSummary, AppError>,
        reply: oneshot::Sender<Result<McpUpdateSystemProxyOutput, AppError>>,
    },
    FinishRevertSystemProxy {
        auth: AuthContext,
        snapshot_id: String,
        change_kind: String,
        target: String,
        settings: crate::config::FileSettingsStore,
        session: super::system_proxy::ProxySession,
        refreshed_services: Option<Vec<String>>,
        result: Result<(), AppError>,
        reply: oneshot::Sender<Result<McpRevertChangeOutput, AppError>>,
    },
    RecordNodeProbeMetrics {
        auth: AuthContext,
        timeout_secs: u64,
        provider: String,
        items: Vec<CompletedNodeProbeItem>,
        reply: oneshot::Sender<Result<McpNodeProbeIpOutput, AppError>>,
    },
    RecordNodeDelayMetrics {
        auth: AuthContext,
        url: String,
        timeout_ms: u32,
        items: Vec<crate::domain::NodeDelayCompletedItem>,
        metrics: Vec<(bool, String, crate::config::NodeMetricsEntry)>,
        reply: oneshot::Sender<Result<McpNodeDelayTestOutput, AppError>>,
    },
    RecordNodeRouteComparisonMetrics {
        auth: AuthContext,
        node_id: String,
        manual_node_ids: std::collections::HashSet<String>,
        provider: String,
        routes: Vec<CompletedRouteCompareItem>,
        reply: oneshot::Sender<Result<McpNodeCompareRoutesOutput, AppError>>,
    },
}

pub(super) struct CompletedRouteCompareItem {
    pub(super) entry: crate::config::NodeMetricsEntry,
    pub(super) delay_error: Option<String>,
    pub(super) ip_error: Option<String>,
}

pub(super) struct CompletedNodeProbeItem {
    pub(super) node_ref: String,
    pub(super) node_id: String,
    pub(super) name: String,
    pub(super) dialers: Vec<String>,
    pub(super) revision: String,
    pub(super) probe: crate::network_test::NodeIpProbeResult,
    pub(super) probed_at: i64,
}

pub(super) struct DaemonMcpBackend {
    event_tx: Sender<DaemonEvent>,
}

impl DaemonMcpBackend {
    pub(super) fn new(event_tx: Sender<DaemonEvent>) -> Self {
        Self { event_tx }
    }

    fn dispatch<T: Send + 'static>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<T, AppError>>) -> DaemonMcpTask,
    ) -> BoxFutureResult<T> {
        let (tx, rx) = oneshot::channel();
        let send_result = self
            .event_tx
            .send(DaemonEvent::McpTask(Box::new(build(tx))));
        Box::pin(async move {
            if send_result.is_err() {
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    "Verge daemon is shutting down",
                ));
            }
            rx.await.map_err(|_| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    "Verge daemon dropped MCP request before replying",
                )
            })?
        })
    }
}

// Reply-only tasks are tuple variants. All other forwarded parameters map
// directly to named task fields, with the reply channel supplied by dispatch.
macro_rules! define_daemon_mcp_methods {
    ($($method:ident() -> $output:ty => $task:ident;)+) => {
        $(
            fn $method(&self) -> BoxFutureResult<$output> {
                self.dispatch(DaemonMcpTask::$task)
            }
        )+
    };
    ($($method:ident($($arg:ident: $ty:ty),+ $(,)?) -> $output:ty => $task:ident;)+) => {
        $(
            fn $method(&self, $($arg: $ty),+) -> BoxFutureResult<$output> {
                self.dispatch(|reply| DaemonMcpTask::$task { $($arg,)+ reply })
            }
        )+
    };
}

impl McpBackend for DaemonMcpBackend {
    define_daemon_mcp_methods! {
        status() -> McpStatusOutput => Status;
        proxies() -> McpProxiesOutput => Proxies;
        rules_summary() -> McpRulesSummaryOutput => RulesSummary;
        doctor() -> McpDoctorOutput => Doctor;
        tailscale_status() -> McpTailscaleStatusOutput => TailscaleStatus;
        profiles() -> McpProfilesOutput => Profiles;
        run_diagnostics() -> McpDiagnosticsReportOutput => RunDiagnostics;
        get_global_layers() -> McpGlobalLayersOutput => GetGlobalLayers;
        rulesets_list() -> McpRuleSetsListOutput => RuleSetsList;
        get_network_test_config() -> McpNetworkTestConfigOutput => GetNetworkTestConfig;
        get_system_proxy() -> McpSystemProxyOutput => GetSystemProxy;
        get_automation() -> McpAutomationOutput => GetAutomation;
        get_app_settings() -> McpAppSettingsOutput => GetAppSettings;
        check_app_update() -> McpAppUpdateStatusOutput => CheckAppUpdate;
        tap_status() -> McpTapStatusOutput => TapStatus;
        tap_get_config() -> McpTapConfigOutput => TapGetConfig;
        tap_get_rules() -> McpTapRulesetOutput => TapGetRules;
    }

    define_daemon_mcp_methods! {
        connections(
            host: Option<String>,
            chain: Option<String>,
            limit: usize,
            include_closed: bool,
        ) -> McpConnectionsOutput => Connections;
        rules(query: Option<String>, limit: usize) -> McpRulesOutput => Rules;
        logs(
            source: Option<crate::domain::LogSource>,
            level: Option<String>,
            limit: usize,
        ) -> McpLogsOutput => Logs;
        delay_test(
            proxy: String,
            url: Option<String>,
            timeout_ms: Option<u32>,
        ) -> McpDelayTestOutput => DelayTest;
        test_group_delay(
            group: String,
            url: Option<String>,
            timeout_ms: Option<u32>,
        ) -> McpGroupDelayOutput => TestGroupDelay;
        explain_rule(target: String) -> McpExplainRuleOutput => ExplainRule;
        merge_preview(yaml: String) -> McpMergePreviewOutput => MergePreview;
        set_mode(auth: AuthContext, mode: RunMode) -> McpSetModeOutput => SetMode;
        select_proxy(
            auth: AuthContext,
            group: String,
            proxy: String,
        ) -> McpSelectProxyOutput => SelectProxy;
        select_fastest_proxy(
            auth: AuthContext,
            group: String,
            retest: bool,
        ) -> McpSelectFastestProxyOutput => SelectFastestProxy;
        close_connections(
            auth: AuthContext,
            id: Option<String>,
            host: Option<String>,
        ) -> McpCloseConnectionsOutput => CloseConnections;
        switch_profile(
            auth: AuthContext,
            profile_id: Option<String>,
            name: Option<String>,
        ) -> McpSwitchProfileOutput => SwitchProfile;
        update_profile(
            auth: AuthContext,
            profile_id: Option<String>,
        ) -> McpUpdateProfileOutput => UpdateProfile;
        add_rule(auth: AuthContext, rule: String, dry_run: bool) -> McpAddRuleOutput => AddRule;
        merge_apply(auth: AuthContext, yaml: String) -> McpMergeApplyOutput => MergeApply;
        pipeline_get(
            scope: String,
            profile_id: Option<String>,
        ) -> McpPipelineGetOutput => PipelineGet;
        pipeline_upsert_step(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            step: serde_json::Value,
            position: Option<usize>,
            expected_revision: Option<String>,
        ) -> McpPipelineMutationOutput => PipelineUpsertStep;
        pipeline_remove_step(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            step_id: String,
            expected_revision: Option<String>,
        ) -> McpPipelineMutationOutput => PipelineRemoveStep;
        pipeline_reorder(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            step_ids: Vec<String>,
            expected_revision: Option<String>,
        ) -> McpPipelineMutationOutput => PipelineReorder;
        pipeline_set_enabled(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            enabled: bool,
            expected_revision: Option<String>,
        ) -> McpPipelineMutationOutput => PipelineSetEnabled;
        pipeline_preview(
            scope: String,
            profile_id: Option<String>,
            pipeline_yaml: Option<String>,
            steps: Option<Vec<serde_json::Value>>,
        ) -> McpPipelinePreviewOutput => PipelinePreview;
        nodes_list(
            source: String,
            profile_id: Option<String>,
            include_hidden: bool,
        ) -> McpNodesListOutput => NodesList;
        node_upsert(
            auth: AuthContext,
            input: McpNodeUpsertInput,
        ) -> McpNodeUpsertOutput => NodeUpsert;
        node_set_hidden(
            auth: AuthContext,
            node_id: Option<String>,
            node_ref: Option<String>,
            hidden: bool,
            expected_revision: Option<u64>,
        ) -> McpNodeSetHiddenOutput => NodeSetHidden;
        node_delete(
            auth: AuthContext,
            node_id: String,
            expected_revision: Option<u64>,
            confirmed: bool,
        ) -> McpNodeDeleteOutput => NodeDelete;
        node_probe_ip(
            auth: AuthContext,
            input: McpNodeProbeIpInput,
        ) -> McpNodeProbeIpOutput => NodeProbeIp;
        node_delay_test(
            auth: AuthContext,
            input: McpNodeDelayTestInput,
        ) -> McpNodeDelayTestOutput => NodeDelayTest;
        node_compare_routes(
            auth: AuthContext,
            input: McpNodeCompareRoutesInput,
        ) -> McpNodeCompareRoutesOutput => NodeCompareRoutes;
        update_network_test_config(
            auth: AuthContext,
            input: McpUpdateNetworkTestConfigInput,
        ) -> McpUpdateNetworkTestConfigOutput => UpdateNetworkTestConfig;
        compose_profile(
            auth: AuthContext,
            profile_id: Option<String>,
            name: String,
            recipe: crate::domain::ComposedRecipe,
            dry_run: bool,
        ) -> McpComposeProfileOutput => ComposeProfile;
        get_composition(
            profile_id: Option<String>,
            name: Option<String>,
        ) -> McpCompositionOutput => GetComposition;
        regenerate_composed_profile(
            auth: AuthContext,
            profile_id: String,
            dry_run: bool,
        ) -> McpComposeProfileOutput => RegenerateComposedProfile;
        ruleset_upsert(
            auth: AuthContext,
            input: McpRuleSetUpsertInput,
        ) -> McpRuleSetUpsertOutput => RuleSetUpsert;
        ruleset_delete(
            auth: AuthContext,
            id: String,
            confirmed: bool,
        ) -> McpRuleSetDeleteOutput => RuleSetDelete;
        get_profile_detail(
            profile_id: Option<String>,
            name: Option<String>,
            section: Option<String>,
            max_chars: Option<usize>,
        ) -> McpProfileDetailOutput => GetProfileDetail;
        preview_profile_merged(
            profile_id: Option<String>,
            name: Option<String>,
            section: Option<String>,
            max_chars: Option<usize>,
        ) -> McpMergedProfilePreviewOutput => PreviewProfileMerged;
        preview_script(
            scope: String,
            profile_id: Option<String>,
            script: String,
            enabled: bool,
        ) -> McpPreviewScriptOutput => PreviewScript;
        create_local_profile(
            auth: AuthContext,
            name: String,
            yaml: String,
            activate: bool,
        ) -> McpCreateLocalProfileOutput => CreateLocalProfile;
        update_profile_yaml(
            auth: AuthContext,
            profile_id: String,
            yaml: String,
            allow_remote_overwrite: bool,
        ) -> McpUpdateProfileYamlOutput => UpdateProfileYaml;
        set_profile_script(
            auth: AuthContext,
            profile_id: String,
            script: String,
            enabled: bool,
        ) -> McpSetScriptOutput => SetProfileScript;
        set_global_script(
            auth: AuthContext,
            script: String,
            enabled: bool,
        ) -> McpSetScriptOutput => SetGlobalScript;
        set_script_enabled(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            enabled: bool,
        ) -> McpSetScriptOutput => SetScriptEnabled;
        save_script_draft(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            script: String,
        ) -> McpSetScriptOutput => SaveScriptDraft;
        publish_script_draft(
            auth: AuthContext,
            scope: String,
            profile_id: Option<String>,
            script: Option<String>,
            expected_revision: String,
        ) -> McpSetScriptOutput => PublishScriptDraft;
        update_profile_meta(
            auth: AuthContext,
            profile_id: String,
            name: Option<String>,
            auto_update_enabled: Option<bool>,
            update_interval_minutes: Option<u64>,
        ) -> McpUpdateProfileMetaOutput => UpdateProfileMeta;
        delete_profile(
            auth: AuthContext,
            profile_id: String,
            confirmed: bool,
        ) -> McpDeleteProfileOutput => DeleteProfile;
        update_network_settings(
            auth: AuthContext,
            input: McpUpdateNetworkSettingsInput,
        ) -> McpUpdateNetworkSettingsOutput => UpdateNetworkSettings;
        revert_last_change(
            auth: AuthContext,
            snapshot_id: Option<String>,
        ) -> McpRevertChangeOutput => RevertLastChange;
        update_system_proxy(
            auth: AuthContext,
            input: McpUpdateSystemProxyInput,
        ) -> McpUpdateSystemProxyOutput => UpdateSystemProxy;
        update_automation(
            auth: AuthContext,
            input: McpUpdateAutomationInput,
        ) -> McpUpdateAutomationOutput => UpdateAutomation;
        revert_failover(
            auth: AuthContext,
            event_id: String,
        ) -> McpRevertFailoverOutput => RevertFailover;
        update_tailscale_settings(
            auth: AuthContext,
            input: McpUpdateTailscaleSettingsInput,
        ) -> McpUpdateTailscaleSettingsOutput => UpdateTailscaleSettings;
        update_app_settings(
            auth: AuthContext,
            input: McpUpdateAppSettingsInput,
        ) -> McpUpdateAppSettingsOutput => UpdateAppSettings;
        update_geodata(
            auth: AuthContext,
            kind: String,
            confirmed: bool,
        ) -> McpUpdateGeoDataOutput => UpdateGeoData;
        tap_read_instance(auth: AuthContext, expected: Option<String>) -> String => TapReadInstance;
        tap_list_flows(
            limit: usize,
            cursor: Option<i64>,
            host: Option<String>,
            kind: Option<String>,
        ) -> McpTapFlowsOutput => TapListFlows;
        tap_get_flow(id: i64) -> McpTapFlowSummary => TapGetFlow;
        tap_update_scope(
            auth: AuthContext,
            input: McpTapUpdateScopeInput,
        ) -> McpTapUpdateScopeOutput => TapUpdateScope;
        tap_control(auth: AuthContext, args: TapControlArgs) -> McpTapControlOutput => TapControl;
        tap_inspect_flow(
            args: crate::mcp::backend::TapInspectFlowArgs,
        ) -> McpTapInspectFlowOutput => TapInspectFlow;
        tap_update_rules(
            auth: AuthContext,
            input: McpTapUpdateRulesInput,
        ) -> McpTapUpdateRulesOutput => TapUpdateRules;
        tap_compose(
            auth: AuthContext,
            input: McpTapComposeInput,
        ) -> McpTapComposeOutput => TapCompose;
    }

    fn tap_wait_events(
        &self,
        args: crate::mcp::backend::TapWaitArgs,
    ) -> BoxFutureResult<crate::mcp::backend::TapWaitOutput> {
        let endpoint = self.dispatch(DaemonMcpTask::TapWaitEndpoint);
        Box::pin(async move {
            let (addr, token) = endpoint.await?;
            wait_tap_events(&addr, &token, &args).await
        })
    }

    fn tap_search_flows(
        &self,
        host: String,
        limit: usize,
        cursor: Option<i64>,
    ) -> BoxFutureResult<McpTapFlowsOutput> {
        self.tap_list_flows(limit, cursor, Some(host), None)
    }
}

type AfterWrite<T> =
    Box<dyn FnOnce(&mut Backend, crate::domain::AppCommandResult) -> Result<T, AppError> + Send>;

enum ProfileWrite<T> {
    Immediate(T),
    Apply(Box<AppCommand>, AfterWrite<T>),
}

// Share the response/undo logic between normal writes and deferred rule checks.
fn dispatch_profile_write<T: Send + 'static>(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    events: &Sender<DaemonEvent>,
    auth: AuthContext,
    reply: oneshot::Sender<Result<T, AppError>>,
    prepared: Result<ProfileWrite<T>, AppError>,
) {
    let (command, after) = match prepared {
        Ok(ProfileWrite::Apply(command, after)) => (*command, after),
        Ok(ProfileWrite::Immediate(output)) => {
            let _ = reply.send(Ok(output));
            return;
        }
        Err(error) => {
            let _ = reply.send(Err(error));
            return;
        }
    };
    let finish = move |backend: &mut Backend,
                       server: &Arc<crate::ipc::IpcServer>,
                       tray_state: &mut tray::TrayState,
                       result: Result<crate::domain::AppCommandResult, AppError>| {
        let output = result.and_then(|res| {
            let output = after(backend, res)?;
            tray_state.invalidate();
            broadcast_profiles_list(backend, server);
            Ok(output)
        });
        let _ = reply.send(output);
    };
    if super::rule_job::required(backend, &command) {
        super::rule_job::start(
            backend,
            events,
            &command,
            mcp_command_context(CommandRisk::LowRiskWrite),
            super::rule_job::Origin::Mcp {
                auth,
                reply: Box::new(finish),
            },
        );
    } else {
        let result = execute_profile_write_via_pipeline(backend, command);
        finish(backend, server, tray_state, result);
    }
}

pub(super) fn handle_task(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    event_tx: &Sender<DaemonEvent>,
    task: DaemonMcpTask,
) {
    match task {
        DaemonMcpTask::Status(reply) => {
            let config = backend.config.clone();
            let has_engine = backend.engine.is_some();
            let runtime_err = backend.runtime_error.as_ref().map(|e| e.message.clone());
            let active_profile = active_profile_summary(backend);
            let profile_count = backend.profiles.list().len();
            let system_proxy_enabled = backend
                .system_proxy
                .state()
                .ok()
                .as_ref()
                .map(SystemProxyState::unified_enabled);
            let core_network = backend.profiles.network_settings().ok();
            let mixed_port = core_network.as_ref().map(|net| net.mixed_port);
            let allow_lan = core_network.as_ref().map(|net| net.allow_lan);
            let tun_enabled = backend
                .tun_lease
                .as_ref()
                .is_some_and(|lease| lease.connected());
            let app_version = super::current_app_version();
            let data_directory = backend.config.data_dir.display().to_string();
            let external_controller = external_controller_summary(core_network.as_ref());
            let tun_failure_alert = format_tun_failure_alert(backend);
            let startup_config_quarantine = format_startup_config_quarantine(backend);
            let desktop_capabilities = Some(format_desktop_capabilities(backend));
            let global_hotkey_status = Some(format_global_hotkey_status(backend));
            let sensitive = backend.sensitive_values();
            let secret = backend.config.secret.clone();
            thread::spawn(move || {
                let result = {
                    let mut core_version = None;
                    let mut mode = None;
                    let mut core_error = runtime_err;
                    if has_engine && let Ok(mut runtime) = config.build_runtime() {
                        match runtime.version() {
                            Ok(v) => core_version = Some(v),
                            Err(err) if core_error.is_none() => core_error = Some(err.message),
                            _ => {}
                        }
                        if let Ok(m) = runtime.mode() {
                            mode = Some(format_run_mode(m));
                        }
                    }
                    let helper_status = format_helper_status(
                        super::tun::helper_status_for_config(&config),
                        &secret,
                        &sensitive,
                    );
                    Ok(McpStatusOutput {
                        core_running: core_version.is_some() || mode.is_some(),
                        core_version,
                        core_error,
                        mode,
                        mixed_port,
                        allow_lan,
                        system_proxy_enabled,
                        tun_enabled,
                        active_profile,
                        profile_count,
                        app_version,
                        data_directory,
                        helper_status,
                        external_controller,
                        tun_failure_alert,
                        startup_config_quarantine,
                        desktop_capabilities,
                        global_hotkey_status,
                    })
                };
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::Proxies(reply) => {
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let snapshot = runtime.proxy_groups()?;
                    Ok(format_proxies_snapshot(snapshot))
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::Connections {
            host,
            chain,
            limit,
            include_closed,
            reply,
        } => {
            if limit == 0 || limit > MAX_CONNECTIONS_LIMIT {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("connections limit must be between 1 and {MAX_CONNECTIONS_LIMIT}"),
                )));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            let secret = backend.config.secret.clone();
            let sensitive_values = backend.sensitive_values();
            let closed_snapshot: Vec<crate::domain::ClosedConnectionEntry> = if include_closed {
                backend.closed_connections.iter().cloned().collect()
            } else {
                Vec::new()
            };
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let snapshot = runtime.connections()?;
                    Ok(build_mcp_connections_output(
                        snapshot,
                        closed_snapshot,
                        host,
                        chain,
                        limit,
                        include_closed,
                        &secret,
                        &sensitive_values,
                    ))
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::Rules {
            query,
            limit,
            reply,
        } => {
            if limit == 0 || limit > MAX_RULES_LIMIT {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("rules limit must be between 1 and {MAX_RULES_LIMIT}"),
                )));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let rules = runtime.rules()?;
                    let total_rules = rules.len();
                    let q = query
                        .as_deref()
                        .map(|v| v.trim().to_ascii_lowercase())
                        .filter(|v| !v.is_empty());
                    let filtered: Vec<McpRuleItem> = rules
                        .into_iter()
                        .filter(|entry| {
                            let Some(ref q) = q else {
                                return true;
                            };
                            entry.kind.to_ascii_lowercase().contains(q)
                                || entry.payload.to_ascii_lowercase().contains(q)
                                || entry.proxy.to_ascii_lowercase().contains(q)
                        })
                        .map(|entry| McpRuleItem {
                            kind: entry.kind,
                            payload: entry.payload,
                            proxy: entry.proxy,
                        })
                        .collect();
                    let matched_rules = filtered.len();
                    Ok(McpRulesOutput {
                        total_rules,
                        matched_rules,
                        rules: filtered.into_iter().take(limit).collect(),
                    })
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::RulesSummary(reply) => {
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let rules = runtime.rules()?;
                    Ok(build_rules_summary(&rules))
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::Logs {
            source,
            level,
            limit,
            reply,
        } => {
            let result = backend
                .recent_logs(source, level.as_deref(), limit)
                .map(|logs| {
                    let items: Vec<McpLogItem> = logs
                        .into_iter()
                        .map(|entry| McpLogItem {
                            source: entry.source,
                            level: entry.level,
                            payload: entry.payload,
                        })
                        .collect();
                    McpLogsOutput {
                        count: items.len(),
                        logs: items,
                    }
                });
            let _ = reply.send(result);
        }
        DaemonMcpTask::Doctor(reply) => {
            let config = backend.config.clone();
            let has_engine = backend.engine.is_some();
            let active_profile = active_profile_summary(backend);
            let system_proxy_enabled = backend
                .system_proxy
                .state()
                .ok()
                .as_ref()
                .map(SystemProxyState::unified_enabled);
            let tun_enabled = backend
                .tun_lease
                .as_ref()
                .is_some_and(|lease| lease.connected());
            let opt = backend.optimization.snapshot();
            let static_config_audit = backend
                .profiles
                .runtime_bytes()
                .ok()
                .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok())
                .map(|yaml| {
                    let (severity, detail) = crate::optimization::audit_runtime_yaml(
                        &yaml,
                        backend.proxy_session.target.is_some(),
                    );
                    McpRuntimeAuditSummary {
                        severity: format!("{severity:?}").to_ascii_lowercase(),
                        detail,
                    }
                });
            let tun_failure_alert = format_tun_failure_alert(backend);
            let startup_config_quarantine = format_startup_config_quarantine(backend);
            thread::spawn(move || {
                let mut core_version = None;
                let mut mode = None;
                if has_engine && let Ok(mut runtime) = config.build_runtime() {
                    core_version = runtime.version().ok();
                    mode = runtime.mode().ok().map(format_run_mode);
                }
                let output = McpDoctorOutput {
                    core_running: core_version.is_some() || mode.is_some(),
                    core_version,
                    mode,
                    system_proxy_enabled,
                    tun_enabled,
                    active_profile,
                    observe_enabled: opt.observe,
                    active_probes_enabled: opt.active_probes,
                    failover_enabled: opt.failover_policy.enabled,
                    recent_failover_events: opt
                        .failover_history
                        .into_iter()
                        .map(|event| McpFailoverEventSummary {
                            id: event.id,
                            timestamp: event.timestamp,
                            group: event.group,
                            from_node: event.previous,
                            to_node: event.selected,
                            reason: event.reason,
                        })
                        .collect(),
                    latest_report: opt.report.as_ref().map(summarize_report_for_mcp),
                    static_config_audit,
                    last_error: opt.error,
                    tun_failure_alert,
                    startup_config_quarantine,
                };
                let _ = reply.send(Ok(output));
            });
        }
        DaemonMcpTask::TailscaleStatus(reply) => {
            let ts_settings = backend
                .profiles
                .network_settings()
                .map(|net| *net.tailscale)
                .unwrap_or_default();
            let settings_summary = tailscale_settings_summary(&ts_settings);
            if !ts_settings.enabled {
                let _ = reply.send(Ok(McpTailscaleStatusOutput {
                    enabled: false,
                    state: "disabled".into(),
                    hostname: Some(settings_summary.hostname.clone()),
                    exit_node: settings_summary.exit_node.clone(),
                    subnets: settings_summary.subnets.clone(),
                    settings: settings_summary,
                    has_login_url: false,
                    detail: Some("Tailscale outbound is disabled in Verge settings".into()),
                }));
                return;
            }
            let config = backend.config.clone();
            let tailscale = backend.engine.as_ref().map(|engine| {
                (
                    config.controller_endpoint(),
                    engine.supervisor.tailscale_monitor(),
                )
            });
            thread::spawn(move || {
                let hostname = Some(settings_summary.hostname.clone());
                let exit_node = settings_summary.exit_node.clone();
                let subnets = settings_summary.subnets.clone();
                let output = match config
                    .build_runtime()
                    .and_then(|runtime| probe_tailscale(runtime, tailscale))
                {
                    Ok(result) => match result.output {
                        AppCommandOutput::Tailscale(status) => match status {
                            TailscaleStatus::Unchecked => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "unchecked".into(),
                                hostname,
                                exit_node,
                                subnets,
                                settings: settings_summary,
                                has_login_url: false,
                                detail: None,
                            },
                            TailscaleStatus::SignIn(_) => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "sign_in_required".into(),
                                hostname,
                                exit_node,
                                subnets,
                                settings: settings_summary,
                                has_login_url: true,
                                detail: Some(
                                    "Tailscale requires sign-in via the Verge Settings page".into(),
                                ),
                            },
                            TailscaleStatus::AwaitingApproval => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "awaiting_approval".into(),
                                hostname,
                                exit_node,
                                subnets,
                                settings: settings_summary,
                                has_login_url: false,
                                detail: Some("Waiting for Tailnet administrator approval".into()),
                            },
                            TailscaleStatus::Authorized { ipv4 } => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "authorized".into(),
                                hostname,
                                exit_node,
                                subnets,
                                settings: settings_summary,
                                has_login_url: false,
                                detail: ipv4.map(|ip| format!("tailnet_ipv4={ip}")),
                            },
                            TailscaleStatus::Unconfirmed => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "unconfirmed".into(),
                                hostname,
                                exit_node,
                                subnets,
                                settings: settings_summary,
                                has_login_url: false,
                                detail: None,
                            },
                        },
                        _ => McpTailscaleStatusOutput {
                            enabled: true,
                            state: "unknown".into(),
                            hostname,
                            exit_node,
                            subnets,
                            settings: settings_summary,
                            has_login_url: false,
                            detail: None,
                        },
                    },
                    Err(err) => McpTailscaleStatusOutput {
                        enabled: true,
                        state: "unavailable".into(),
                        hostname,
                        exit_node,
                        subnets,
                        settings: settings_summary,
                        has_login_url: false,
                        detail: Some(err.message),
                    },
                };
                let _ = reply.send(Ok(output));
            });
        }
        DaemonMcpTask::Profiles(reply) => {
            let selected = backend.profiles.selected().cloned();
            let summaries = backend
                .profiles
                .list()
                .iter()
                .map(|profile| {
                    let (rule_count, proxy_group_count) = backend
                        .profiles
                        .yaml(&profile.id)
                        .ok()
                        .and_then(|yaml| serde_yaml::from_str::<serde_yaml::Value>(&yaml).ok())
                        .map(|doc| {
                            let rules = doc
                                .get("rules")
                                .and_then(serde_yaml::Value::as_sequence)
                                .map_or(0, Vec::len);
                            let groups = doc
                                .get("proxy-groups")
                                .and_then(serde_yaml::Value::as_sequence)
                                .map_or(0, Vec::len);
                            (rules, groups)
                        })
                        .unwrap_or((0, 0));
                    let source_kind = profile.kind_str();
                    McpProfileSummary {
                        id: profile.id.as_str().to_owned(),
                        name: profile.name.clone(),
                        source_kind: source_kind.into(),
                        is_active: selected.as_ref() == Some(&profile.id),
                        updated_at: profile.updated_at,
                        rule_count,
                        proxy_group_count,
                        consecutive_failures: profile.consecutive_failures,
                    }
                })
                .collect();
            let _ = reply.send(Ok(McpProfilesOutput {
                selected_profile_id: selected.map(|id| id.as_str().to_owned()),
                profiles: summaries,
            }));
        }
        DaemonMcpTask::DelayTest {
            proxy,
            url,
            timeout_ms,
            reply,
        } => {
            let (proxy, url, timeout_ms) =
                match validate_delay_inputs(&proxy, url.as_deref(), timeout_ms) {
                    Ok(values) => values,
                    Err(err) => {
                        let _ = reply.send(Err(err));
                        return;
                    }
                };
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result =
                    test_proxy_delay_blocking(&config, &proxy, &url, timeout_ms).map(|delay_ms| {
                        McpDelayTestOutput {
                            proxy,
                            url,
                            timeout_ms,
                            delay_ms,
                        }
                    });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TestGroupDelay {
            group,
            url,
            timeout_ms,
            reply,
        } => {
            let (group, url, timeout_ms) =
                match validate_delay_inputs(&group, url.as_deref(), timeout_ms) {
                    Ok(values) => values,
                    Err(err) => {
                        let _ = reply.send(Err(err));
                        return;
                    }
                };
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result = test_group_delay_blocking(&config, &group, &url, timeout_ms);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::ExplainRule { target, reply } => {
            if let Err(err) = parse_explain_target(&target) {
                let _ = reply.send(Err(err));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let rules = runtime.rules()?;
                    let explained = explain_rule(&rules, &target)?;
                    Ok(McpExplainRuleOutput {
                        target: explained.input,
                        normalized_host: explained.normalized_target,
                        target_kind: format!("{:?}", explained.target_kind).to_ascii_lowercase(),
                        matched: explained.matched,
                        rule_index: explained.rule_index,
                        rule_type: explained.rule_kind,
                        payload: explained.rule_payload,
                        proxy: explained.proxy,
                        note: explained.note.unwrap_or_default(),
                    })
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::MergePreview { yaml, reply } => {
            let result = (|| {
                let mut candidate = crate::config::parse_merge_yaml(&yaml)?;
                let current_draft = backend.profiles.global_pipeline_draft().clone();
                crate::config::pipeline::restore_pipeline_placeholders(
                    &current_draft,
                    &mut candidate,
                )?;
                let profile_id = backend.profiles.selected().cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::Conflict,
                        "no active profile is selected; select a profile before previewing merge YAML",
                    )
                })?;
                let sensitive = backend.sensitive_values();
                let refs = sensitive_refs(&sensitive);
                let redact = text_redactor(backend, &refs);
                let (diff, _, _) = backend
                    .profiles
                    .preview_pipeline_diff_ephemeral(
                        None,
                        &profile_id,
                        &candidate,
                        &backend.config.secret,
                        &refs,
                    )
                    .map_err(|err| AppError::new(err.code, redact(&err.message)))?;
                Ok(McpMergePreviewOutput {
                    profile_id: diff.profile_id.as_str().to_owned(),
                    changed_keys: diff.changed_keys,
                    changes: diff
                        .changes
                        .into_iter()
                        .map(|item| McpMergeKeyChange {
                            key: item.key,
                            change_kind: item.change_kind,
                            before: item.before,
                            after: item.after,
                        })
                        .collect(),
                    note: diff.note,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::RunDiagnostics(reply) => {
            let context = backend.optimization_context();
            thread::spawn(move || {
                let result = crate::optimization::run_readonly_check(&context)
                    .map(|report| summarize_report_for_mcp(&report));
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::SetMode { auth, mode, reply } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let res =
                    execute_runtime_write_via_pipeline(backend, RuntimeCommand::SetMode { mode })?;
                tray_state.invalidate();
                tray::send_response(
                    server,
                    backend.execute(UiRequest::Runtime(RuntimeCommand::GetMode)),
                );
                Ok(McpSetModeOutput {
                    mode: format_run_mode(mode),
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::SelectProxy {
            auth,
            group,
            proxy,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let group = group.trim().to_owned();
                let proxy = proxy.trim().to_owned();
                if group.is_empty() || proxy.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "both group and proxy node names must be non-empty",
                    ));
                }
                let res = execute_runtime_write_via_pipeline(
                    backend,
                    RuntimeCommand::SelectProxy {
                        group: group.clone(),
                        proxy: proxy.clone(),
                    },
                )?;
                tray_state.invalidate();
                let mut proxies_resp =
                    backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
                backend.order_proxy_groups(&mut proxies_resp);
                tray::send_response(server, proxies_resp);
                Ok(McpSelectProxyOutput {
                    group,
                    proxy,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::SelectFastestProxy {
            auth,
            group,
            retest,
            reply,
        } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            if backend.optimization.verifying() {
                let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
                return;
            }
            let group = group.trim().to_owned();
            if group.is_empty() {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "group name must be non-empty",
                )));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let chosen = select_fastest_candidate_blocking(&config, &group, retest);
                match chosen {
                    Ok((selected_proxy, delay_ms, candidates_considered)) => {
                        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                            DaemonMcpCommit::SelectFastest {
                                auth,
                                group,
                                selected_proxy,
                                delay_ms,
                                retested: retest,
                                candidates_considered,
                                reply,
                            },
                        )));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err));
                    }
                }
            });
        }
        DaemonMcpTask::CloseConnections {
            auth,
            id,
            host,
            reply,
        } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            if backend.optimization.verifying() {
                let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
                return;
            }
            let id = id.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            let host = host.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
            if id.is_none() && host.is_none() {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "verge_close_connections requires at least one of 'id' or 'host'",
                )));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let config = backend.config.clone();
            let mcp_state = backend.mcp.shared_state();
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    mcp_state.revalidate_write(&auth)?;
                    let target_ids: Vec<String> = if let Some(exact_id) = id {
                        vec![exact_id]
                    } else {
                        let host_q = host.as_deref().unwrap_or_default().to_ascii_lowercase();
                        let snapshot = runtime.connections()?;
                        snapshot
                            .connections
                            .into_iter()
                            .filter(|conn| {
                                conn.host.to_ascii_lowercase().contains(&host_q)
                                    || conn.destination.to_ascii_lowercase().contains(&host_q)
                            })
                            .map(|conn| conn.id)
                            .collect()
                    };
                    let mut closed: Vec<String> = Vec::new();
                    for conn_id in target_ids {
                        mcp_state.revalidate_write(&auth)?;
                        if runtime.close_connection(&conn_id).is_ok() {
                            closed.push(conn_id);
                        }
                    }
                    let closed_count = closed.len();
                    Ok(McpCloseConnectionsOutput {
                        closed_count,
                        closed_ids: closed,
                        summary: format!("Closed {closed_count} matching connection(s)"),
                    })
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::SwitchProfile {
            auth,
            profile_id,
            name,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let target = if let Some(raw_id) = profile_id {
                    let parsed = ProfileId::parse(raw_id)?;
                    backend
                        .profiles
                        .list()
                        .iter()
                        .find(|p| p.id == parsed)
                        .cloned()
                        .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?
                } else if let Some(raw_name) = name {
                    let needle = raw_name.trim().to_ascii_lowercase();
                    let matches: Vec<_> = backend
                        .profiles
                        .list()
                        .iter()
                        .filter(|p| p.name.trim().to_ascii_lowercase() == needle)
                        .cloned()
                        .collect();
                    match matches.as_slice() {
                        [] => {
                            return Err(AppError::new(
                                ErrorCode::NotFound,
                                format!("No profile named '{raw_name}'"),
                            ));
                        }
                        [only] => only.clone(),
                        _ => {
                            return Err(AppError::new(
                                ErrorCode::Conflict,
                                format!(
                                    "Multiple profiles match name '{raw_name}'; specify profile_id"
                                ),
                            ));
                        }
                    }
                } else {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "specify either profile_id or name",
                    ));
                };
                backend.profiles.validate_agent_profile_switch(&target.id)?;
                backend.mcp.shared_state().revalidate_write(&auth)?;
                Ok(ProfileWrite::Apply(
                    Box::new(AppCommand::SelectProfile {
                        id: target.id.clone(),
                    }),
                    Box::new(move |_, res| {
                        Ok(McpSwitchProfileOutput {
                            profile_id: target.id.as_str().to_owned(),
                            profile_name: target.name,
                            summary: res.summary,
                        })
                    }),
                ))
            })();
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::UpdateProfile {
            auth,
            profile_id,
            reply,
        } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            if backend.optimization.verifying() {
                let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
                return;
            }
            let target_id = match profile_id {
                Some(raw) => match ProfileId::parse(raw) {
                    Ok(id) => id,
                    Err(err) => {
                        let _ = reply.send(Err(err));
                        return;
                    }
                },
                None => match backend.profiles.selected().cloned() {
                    Some(id) => id,
                    None => {
                        let _ = reply.send(Err(AppError::new(
                            ErrorCode::Conflict,
                            "no active profile selected",
                        )));
                        return;
                    }
                },
            };
            let job = match backend
                .update_scheduler
                .claim_manual(&backend.profiles, &target_id)
            {
                Ok(job) => job,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let profile_name = backend
                .profiles
                .list()
                .iter()
                .find(|p| p.id == job.id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| job.id.as_str().to_owned());
            let expected_instance_meta = backend.profiles.profile_instance_meta(&job.id);
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let fetched = crate::application::ReqwestProfileFetcher::new(
                    Duration::from_secs(20),
                    8 * 1024 * 1024,
                )
                .and_then(|mut fetcher| fetcher.fetch(&job.url, job.user_agent.as_deref()));
                let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                    DaemonMcpCommit::UpdateProfileYaml {
                        auth,
                        profile_id: job.id,
                        profile_name,
                        expected_instance_meta,
                        result: fetched,
                        reply,
                    },
                )));
            });
        }
        DaemonMcpTask::AddRule {
            auth,
            rule,
            dry_run,
            reply,
        } => {
            let result = (|| {
                let request = parse_pin_rule_spec(&rule)?;
                let built_rule = request.build_rule()?;
                if dry_run {
                    let res = backend.execute_profile_with_context(
                        AppCommand::PreviewPinConnectionRule { request },
                        mcp_command_context(CommandRisk::ReadOnly),
                    )?;
                    let AppCommandOutput::PinRulePreview {
                        rule,
                        next_merge_yaml: _,
                        profile_id,
                    } = res.output
                    else {
                        return Err(AppError::new(
                            ErrorCode::PlatformFailed,
                            "unexpected output from pin rule preview",
                        ));
                    };
                    let target_profile_id = profile_id
                        .clone()
                        .or_else(|| backend.profiles.selected().cloned());
                    let preview_diff = if let Some(pid) = target_profile_id {
                        let current_profile_merge = backend.profiles.profile_merge_yaml(&pid)?;
                        let raw_next_merge =
                            crate::config::upsert_pinned_rule(&current_profile_merge, &rule)?;
                        let sensitive = backend.sensitive_values();
                        let refs = sensitive_refs(&sensitive);
                        let diff = backend.profiles.preview_profile_merge_diff(
                            &pid,
                            &raw_next_merge,
                            &backend.config.secret,
                            &refs,
                        )?;
                        Some(McpMergePreviewOutput {
                            profile_id: diff.profile_id.as_str().to_owned(),
                            changed_keys: diff.changed_keys,
                            changes: diff
                                .changes
                                .into_iter()
                                .map(|item| McpMergeKeyChange {
                                    key: item.key,
                                    change_kind: item.change_kind,
                                    before: item.before,
                                    after: item.after,
                                })
                                .collect(),
                            note: diff.note,
                        })
                    } else {
                        None
                    };
                    let pipeline_disabled = profile_id
                        .as_ref()
                        .or_else(|| backend.profiles.selected())
                        .is_some_and(|pid| !backend.profiles.profile_merge_enabled(pid));
                    return Ok(McpAddRuleOutput {
                        rule,
                        dry_run: true,
                        summary: res.summary,
                        pipeline_disabled,
                        preview_profile_id: profile_id.map(|id| id.as_str().to_owned()),
                        preview_diff,
                    });
                }
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let selected = backend.profiles.selected().cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "no active profile selected; activate a profile before pinning a rule",
                    )
                })?;
                let previous_merge_yaml = backend.profiles.profile_merge_yaml(&selected)?;
                let previous_merge_enabled_override =
                    backend.profiles.profile_merge_enabled_override(&selected);
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::PinConnectionRule { request },
                )?;
                let (applied_rule, pipeline_enabled) = match res.output {
                    AppCommandOutput::PinnedRule { rule, enabled, .. } => (
                        rule,
                        enabled
                            .unwrap_or_else(|| backend.profiles.profile_merge_enabled(&selected)),
                    ),
                    _ => (
                        built_rule,
                        backend.profiles.profile_merge_enabled(&selected),
                    ),
                };
                let after_fingerprint =
                    compute_profile_merge_config_fingerprint(backend, &selected)?;
                let selected_id_str = selected.as_str().to_owned();
                backend.mcp.shared_state().push_undo_snapshot(
                    "profile_merge_config",
                    selected_id_str,
                    format!("Pinned rule {applied_rule}"),
                    after_fingerprint,
                    McpUndoPayload::ProfileMergeConfig {
                        profile_id: selected,
                        previous_merge_yaml,
                        previous_merge_enabled_override,
                    },
                );
                tray_state.invalidate();
                Ok(McpAddRuleOutput {
                    rule: applied_rule,
                    dry_run: false,
                    summary: res.summary,
                    pipeline_disabled: !pipeline_enabled,
                    preview_profile_id: None,
                    preview_diff: None,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::MergeApply { auth, yaml, reply } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let mut parsed = crate::config::parse_merge_yaml(&yaml)?;
                let before_restore = parsed.clone();
                let current_draft = backend.profiles.global_pipeline_draft().clone();
                crate::config::pipeline::restore_and_validate_pipeline_for_agent(
                    &current_draft,
                    &mut parsed,
                )?;
                let effective_yaml = if parsed != before_restore {
                    crate::config::pipeline::serialize_pipeline_yaml(&parsed)?
                } else {
                    yaml
                };
                validate_agent_pipeline_js_steps(
                    backend,
                    None,
                    &current_draft,
                    &parsed,
                    "agent merge apply",
                )?;
                backend
                    .profiles
                    .validate_agent_merge_update(&effective_yaml)
                    .map_err(|err| {
                        AppError::new(err.code, backend.redact_log_text(&err.message))
                    })?;
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let previous_merge_yaml = backend.profiles.merge_yaml()?;
                let previous_merge_enabled_override =
                    backend.profiles.global_merge_enabled_override();
                let next_enabled_override =
                    if !parsed.steps.is_empty() && !backend.profiles.global_merge_enabled() {
                        Some(true)
                    } else {
                        previous_merge_enabled_override
                    };
                let res =
                    backend.execute_mcp_merge_write(&effective_yaml, next_enabled_override)?;
                let after_fingerprint = compute_merge_config_fingerprint(backend)?;
                backend.mcp.shared_state().push_undo_snapshot(
                    "merge_config",
                    "global",
                    "Updated global merge configuration",
                    after_fingerprint,
                    McpUndoPayload::MergeConfig {
                        previous_merge_yaml,
                        previous_merge_enabled_override,
                    },
                );
                tray_state.invalidate();
                Ok(McpMergeApplyOutput {
                    applied: true,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelineGet {
            scope,
            profile_id,
            reply,
        } => {
            let result = handle_pipeline_get(backend, &scope, profile_id.as_deref());
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelineUpsertStep {
            auth,
            scope,
            profile_id,
            step,
            position,
            expected_revision,
            reply,
        } => {
            let result = handle_pipeline_upsert_step(
                backend,
                &auth,
                &scope,
                profile_id.as_deref(),
                step,
                position,
                expected_revision.as_deref(),
            );
            if result.is_ok() {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelineRemoveStep {
            auth,
            scope,
            profile_id,
            step_id,
            expected_revision,
            reply,
        } => {
            let result = handle_pipeline_remove_step(
                backend,
                &auth,
                &scope,
                profile_id.as_deref(),
                &step_id,
                expected_revision.as_deref(),
            );
            if result.is_ok() {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelineReorder {
            auth,
            scope,
            profile_id,
            step_ids,
            expected_revision,
            reply,
        } => {
            let result = handle_pipeline_reorder(
                backend,
                &auth,
                &scope,
                profile_id.as_deref(),
                &step_ids,
                expected_revision.as_deref(),
            );
            if result.is_ok() {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelineSetEnabled {
            auth,
            scope,
            profile_id,
            enabled,
            expected_revision,
            reply,
        } => {
            let result = handle_pipeline_set_enabled(
                backend,
                &auth,
                &scope,
                profile_id.as_deref(),
                enabled,
                expected_revision.as_deref(),
            );
            if result.is_ok() {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::PipelinePreview {
            scope,
            profile_id,
            pipeline_yaml,
            steps,
            reply,
        } => {
            let result = handle_pipeline_preview(
                backend,
                &scope,
                profile_id.as_deref(),
                pipeline_yaml.as_deref(),
                steps,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::NodesList {
            source,
            profile_id,
            include_hidden,
            reply,
        } => {
            let result = handle_nodes_list(backend, &source, profile_id.as_deref(), include_hidden);
            let _ = reply.send(result);
        }
        DaemonMcpTask::NodeUpsert { auth, input, reply } => {
            let result = handle_node_upsert(backend, &auth, input);
            if result.is_ok() {
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::NodeSetHidden {
            auth,
            node_id,
            node_ref,
            hidden,
            expected_revision,
            reply,
        } => {
            let result = handle_node_set_hidden(
                backend,
                &auth,
                node_id.as_deref(),
                node_ref.as_deref(),
                hidden,
                expected_revision,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::NodeDelete {
            auth,
            node_id,
            expected_revision,
            confirmed,
            reply,
        } => {
            let result = handle_node_delete(backend, &auth, &node_id, expected_revision, confirmed);
            if let Ok(ref out) = result
                && out.deleted
            {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::NodeProbeIp { auth, input, reply } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            let probed_at = current_unix_timestamp();
            let profiles = backend.profiles.clone();
            let worker = backend.probes.worker.clone();
            let binary = backend.config.binary.clone();
            let compiled_dir = backend.config.paths().compiled_dir();
            let provider_settings = backend.ip_provider_settings.clone();
            let provider_label = ip_provider_kind_label(provider_settings.active).to_owned();
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let prepared = match prepare_node_probe_batch(&profiles, &input) {
                    Ok(plan) => plan,
                    Err(err) => {
                        let _ = reply.send(Err(err));
                        return;
                    }
                };
                drop(profiles);
                let timeout_secs = prepared.timeout_secs;
                let timeout = Duration::from_secs(timeout_secs);
                let targets = prepared.targets;
                let specs: Vec<crate::mihomo::probe::ProbeTargetSpec> =
                    targets.iter().map(|target| target.spec.clone()).collect();
                let provider_fallback = provider_label.clone();
                let batch_result = crate::mihomo::probe::run_probe_batch_with_concurrency(
                    &worker,
                    &binary,
                    &compiled_dir,
                    &specs,
                    super::ip_probe_concurrency(&provider_settings),
                    |endpoint| match crate::network_test::probe_exit_ip_via_proxy(
                        &endpoint.proxy_url,
                        &provider_settings,
                        timeout,
                    ) {
                        Ok(result) => result,
                        Err(error) => crate::network_test::NodeIpProbeResult {
                            ipv4: None,
                            ipv6: None,
                            ipv4_error: Some(error.message.clone()),
                            ipv6_error: Some(error.message),
                            provider_id: provider_fallback.clone(),
                        },
                    },
                );
                match batch_result {
                    Ok(observations) => {
                        let items = targets
                            .into_iter()
                            .zip(observations)
                            .map(|(target, probe)| CompletedNodeProbeItem {
                                node_ref: target.node_ref,
                                node_id: target.node_id,
                                name: target.name,
                                dialers: target.dialers,
                                revision: target.node_revision,
                                probe,
                                probed_at,
                            })
                            .collect();
                        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                            DaemonMcpCommit::RecordNodeProbeMetrics {
                                auth,
                                timeout_secs,
                                provider: provider_label,
                                items,
                                reply,
                            },
                        )));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err));
                    }
                }
            });
        }
        DaemonMcpTask::NodeDelayTest { auth, input, reply } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            let raw_url = input
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://www.gstatic.com/generate_204");
            let validated_url = match crate::mcp::security::validate_mcp_public_http_url(
                raw_url,
                false,
                "delay test URL",
            ) {
                Ok(parsed) => parsed.to_string(),
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let timeout_ms = input.timeout_ms.unwrap_or(5000);
            let prepared = match prepare_node_delay_batch(
                &backend.profiles,
                &input.node_refs,
                &validated_url,
                timeout_ms,
                backend.engine.is_some(),
            ) {
                Ok(plan) => plan,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            if prepared.ephemeral_targets.is_empty() && prepared.provider_targets.is_empty() {
                let out = commit_node_delay_metrics(
                    backend,
                    &auth,
                    prepared.url,
                    prepared.timeout_ms,
                    prepared.immediate_errors,
                    Vec::new(),
                );
                let _ = reply.send(out);
                return;
            }
            let job_guard = match super::try_acquire_node_delay_slot(&backend.active_node_delay_jobs)
            {
                Ok(guard) => guard,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let worker = backend.probes.worker.clone();
            let binary = backend.config.binary.clone();
            let compiled_dir = backend.config.paths().compiled_dir();
            let config = backend.config.clone();
            let probed_at = current_unix_timestamp();
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let _guard = job_guard;
                let mut all_items = prepared.immediate_errors;
                let mut all_metrics: Vec<(bool, String, crate::config::NodeMetricsEntry)> =
                    Vec::new();
                if !prepared.provider_targets.is_empty() {
                    let provider_items = crate::mihomo::probe::run_bounded_with_state(
                        &prepared.provider_targets,
                        crate::mihomo::probe::MAX_CONCURRENT_PROBE_REQUESTS,
                        || config.build_runtime(),
                        |runtime, target| {
                            let delay = runtime.as_mut().map_err(|error| error.clone()).and_then(
                                |runtime| {
                                    crate::application::RuntimeControl::provider_proxy_delay(
                                        runtime,
                                        &target.provider,
                                        &target.proxy,
                                        &prepared.url,
                                        prepared.timeout_ms,
                                    )
                                },
                            );
                            super::node_delay_item(&target.node_ref, delay)
                        },
                    );
                    all_items.extend(provider_items);
                }
                if !prepared.ephemeral_targets.is_empty() {
                    let specs: Vec<crate::mihomo::probe::ProbeTargetSpec> = prepared
                        .ephemeral_targets
                        .iter()
                        .map(|t| t.spec.clone())
                        .collect();
                    let test_url = prepared.url.clone();
                    let test_timeout = prepared.timeout_ms;
                    match crate::mihomo::probe::run_probe_batch_with_concurrency(
                        &worker,
                        &binary,
                        &compiled_dir,
                        &specs,
                        crate::mihomo::probe::MAX_CONCURRENT_DELAY_REQUESTS,
                        |endpoint| {
                            crate::network_test::probe_delay_via_proxy(
                                &endpoint.proxy_url,
                                &test_url,
                                test_timeout,
                            )
                        },
                    ) {
                        Ok(results) => {
                            for (target, res) in
                                prepared.ephemeral_targets.into_iter().zip(results)
                            {
                                let item = super::node_delay_item(&target.node_ref, res);
                                if let Some(delay_ms) = item.delay_ms.filter(|&d| d > 0) {
                                    all_metrics.push((
                                        target.node_ref.starts_with("manual:"),
                                        target.node_ref,
                                        crate::config::NodeMetricsEntry {
                                            node_id: target.node_id,
                                            dialers: target.dialers,
                                            revision: target.node_revision,
                                            ipv4: None,
                                            ipv6: None,
                                            delay_ms: Some(delay_ms),
                                            probed_at,
                                        },
                                    ));
                                }
                                all_items.push(item);
                            }
                        }
                        Err(err) => {
                            let _ = reply.send(Err(err));
                            return;
                        }
                    }
                }
                let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                    DaemonMcpCommit::RecordNodeDelayMetrics {
                        auth,
                        url: prepared.url,
                        timeout_ms: prepared.timeout_ms,
                        items: all_items,
                        metrics: all_metrics,
                        reply,
                    },
                )));
            });
        }
        DaemonMcpTask::NodeCompareRoutes { auth, input, reply } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            let node_id = match normalize_pool_node_id(&input.node_id, "node_id") {
                Ok(id) => id,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let mut relays = Vec::with_capacity(input.relays.len());
            let mut seen = BTreeSet::new();
            for raw in &input.relays {
                let normalized = match normalize_pool_node_id(raw, "relays") {
                    Ok(id) => id,
                    Err(err) => {
                        let _ = reply.send(Err(err));
                        return;
                    }
                };
                if normalized == node_id {
                    let _ = reply.send(Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Select 1–23 relays distinct from the exit node",
                    )));
                    return;
                }
                if !seen.insert(normalized.clone()) {
                    let _ = reply.send(Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("duplicate relay node ID '{normalized}'"),
                    )));
                    return;
                }
                relays.push(normalized);
            }
            if relays.is_empty() || relays.len() >= 24 {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Select 1–23 relays distinct from the exit node",
                )));
                return;
            }
            let mut manual_node_ids = std::collections::HashSet::new();
            if backend.profiles.nodes().get(&node_id).is_some() {
                manual_node_ids.insert(node_id.clone());
            }
            for relay in &relays {
                if backend.profiles.nodes().get(relay).is_some() {
                    manual_node_ids.insert(relay.clone());
                }
            }
            let pool = match backend.profiles.pool_proxies() {
                Ok(pool) => pool,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let probed_at = current_unix_timestamp();
            let mut dns_resolver = ProbeDnsResolver::new(&backend.profiles);
            let mut entries = Vec::with_capacity(relays.len() + 1);
            let mut specs = Vec::with_capacity(relays.len() + 1);
            for dialers in
                std::iter::once(Vec::new()).chain(relays.iter().map(|relay| vec![relay.clone()]))
            {
                let mut target =
                    match prepare_route_from_pool(&pool, &node_id, node_id.clone(), &dialers) {
                        Ok(target) => target,
                        Err(err) => {
                            let _ = reply.send(Err(err));
                            return;
                        }
                    };
                target.spec.dns = dns_resolver.resolve_route_dns(None, &node_id, &dialers, None);
                specs.push(target.spec);
                entries.push(crate::config::NodeMetricsEntry {
                    node_id: node_id.clone(),
                    dialers,
                    revision: target.node_revision,
                    probed_at,
                    ipv4: None,
                    ipv6: None,
                    delay_ms: None,
                });
            }
            let job_guard = match super::try_acquire_node_delay_slot(&backend.active_node_delay_jobs)
            {
                Ok(guard) => guard,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let worker = backend.probes.worker.clone();
            let binary = backend.config.binary.clone();
            let compiled_dir = backend.config.paths().compiled_dir();
            let provider_settings = backend.ip_provider_settings.clone();
            let provider_label = ip_provider_kind_label(provider_settings.active).to_owned();
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let _guard = job_guard;
                match crate::mihomo::probe::run_probe_batch_with_concurrency(
                    &worker,
                    &binary,
                    &compiled_dir,
                    &specs,
                    super::ip_probe_concurrency(&provider_settings),
                    |endpoint| {
                        crate::network_test::probe_route_delay_and_ip_via_proxy(
                            &endpoint.proxy_url,
                            &provider_settings,
                        )
                    },
                ) {
                    Ok(samples) => {
                        let routes: Vec<CompletedRouteCompareItem> = entries
                            .into_iter()
                            .zip(samples)
                            .map(|(mut entry, (delay_res, ip_res))| {
                                let delay_error = match delay_res {
                                    Ok(ms) => {
                                        entry.delay_ms = Some(ms);
                                        None
                                    }
                                    Err(err) => Some(err.message),
                                };
                                let ip_error = match ip_res {
                                    Ok(ip) => {
                                        entry.ipv4 = ip.ipv4;
                                        entry.ipv6 = ip.ipv6;
                                        if entry.ipv4.is_none() && entry.ipv6.is_none() {
                                            ip.ipv4_error.or(ip.ipv6_error)
                                        } else {
                                            None
                                        }
                                    }
                                    Err(err) => Some(err.message),
                                };
                                CompletedRouteCompareItem {
                                    entry,
                                    delay_error,
                                    ip_error,
                                }
                            })
                            .collect();
                        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                            DaemonMcpCommit::RecordNodeRouteComparisonMetrics {
                                auth,
                                node_id,
                                manual_node_ids,
                                provider: provider_label,
                                routes,
                                reply,
                            },
                        )));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err));
                    }
                }
            });
        }
        DaemonMcpTask::GetNetworkTestConfig(reply) => {
            let _ = reply.send(Ok(build_network_test_config_output(backend)));
        }
        DaemonMcpTask::UpdateNetworkTestConfig { auth, input, reply } => {
            let result = handle_update_network_test_config(backend, &auth, input);
            if matches!(&result, Ok(out) if out.applied) {
                tray_state.invalidate();
                broadcast_network_test_state(backend, server);
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::ComposeProfile {
            auth,
            profile_id,
            name,
            recipe,
            dry_run,
            reply,
        } => {
            let result = (|| {
                if !dry_run {
                    backend.mcp.shared_state().revalidate_write(&auth)?;
                }
                let trimmed_name = name.trim().to_owned();
                if trimmed_name.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "profile name must not be empty",
                    ));
                }
                let parsed_id = profile_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ProfileId::parse)
                    .transpose()?;
                backend
                    .profiles
                    .validate_agent_composed_profile_write(parsed_id.as_ref(), &recipe)?;
                if dry_run {
                    let output = crate::config::compose_profile_yaml(
                        &recipe,
                        backend.profiles.nodes(),
                        &backend.profiles,
                    )?;
                    let sensitive = backend.sensitive_values();
                    let sensitive_refs = sensitive_refs(&sensitive);
                    let (yaml, _, _, _) = crate::config::redact_yaml_str(
                        &output.yaml,
                        &backend.config.secret,
                        &sensitive_refs,
                        None,
                        usize::MAX,
                    )?;
                    let revision = backend.profiles.nodes().revision();
                    return Ok(ProfileWrite::Immediate(McpComposeProfileOutput {
                        profile_id: parsed_id.map(|id| id.as_str().to_owned()),
                        name: trimmed_name.clone(),
                        dry_run: true,
                        saved: false,
                        node_count: output.node_count,
                        yaml,
                        missing_node_ids: output.missing_node_ids,
                        warnings: output.warnings,
                        revision,
                        summary: format!(
                            "Previewed composed profile '{trimmed_name}' ({} nodes); not saved",
                            output.node_count
                        ),
                    }));
                }
                let id = match parsed_id {
                    Some(id) => id,
                    None => generate_composed_profile_id(backend)?,
                };
                Ok(ProfileWrite::Apply(
                    Box::new(AppCommand::ComposeProfile {
                        id: Some(id),
                        name: trimmed_name,
                        recipe: Box::new(recipe),
                    }),
                    Box::new(move |backend, res| {
                        let AppCommandOutput::ComposedProfile(composed) = res.output else {
                            return Err(AppError::new(
                                ErrorCode::PlatformFailed,
                                "unexpected response for composed profile write",
                            ));
                        };
                        let node_count = composed.node_count;
                        let sensitive = backend.sensitive_values();
                        let sensitive_refs = sensitive_refs(&sensitive);
                        let (yaml, _, _, _) = crate::config::redact_yaml_str(
                            &composed.yaml,
                            &backend.config.secret,
                            &sensitive_refs,
                            None,
                            usize::MAX,
                        )?;
                        Ok(McpComposeProfileOutput {
                            profile_id: Some(composed.id.as_str().to_owned()),
                            name: composed.name.clone(),
                            dry_run: false,
                            saved: true,
                            node_count,
                            yaml,
                            missing_node_ids: composed.missing_node_ids,
                            warnings: composed.warnings,
                            revision: composed.revision,
                            summary: format!(
                                "Saved composed profile '{}' ({}) ({node_count} nodes)",
                                composed.name,
                                composed.id.as_str()
                            ),
                        })
                    }),
                ))
            })();
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::GetComposition {
            profile_id,
            name,
            reply,
        } => {
            let result = handle_get_composition(backend, profile_id.as_deref(), name.as_deref());
            let _ = reply.send(result);
        }
        DaemonMcpTask::RegenerateComposedProfile {
            auth,
            profile_id,
            dry_run,
            reply,
        } => {
            let result: Result<ProfileWrite<McpComposeProfileOutput>, AppError> = (|| {
                if !dry_run {
                    backend.mcp.shared_state().revalidate_write(&auth)?;
                }
                let pid = ProfileId::parse(&profile_id)?;
                let existing = backend
                    .profiles
                    .list()
                    .iter()
                    .find(|p| p.id == pid)
                    .cloned()
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                let recipe = backend.profiles.composed_recipe(&pid)?;
                backend
                    .profiles
                    .validate_agent_composed_profile_write(Some(&pid), &recipe)?;
                if dry_run {
                    let output = crate::config::compose_profile_yaml(
                        &recipe,
                        backend.profiles.nodes(),
                        &backend.profiles,
                    )?;
                    let sensitive = backend.sensitive_values();
                    let sensitive_refs = sensitive_refs(&sensitive);
                    let (yaml, _, _, _) = crate::config::redact_yaml_str(
                        &output.yaml,
                        &backend.config.secret,
                        &sensitive_refs,
                        None,
                        usize::MAX,
                    )?;
                    let revision = backend.profiles.nodes().revision();
                    return Ok(ProfileWrite::Immediate(McpComposeProfileOutput {
                        profile_id: Some(pid.as_str().to_owned()),
                        name: existing.name.clone(),
                        dry_run: true,
                        saved: false,
                        node_count: output.node_count,
                        yaml,
                        missing_node_ids: output.missing_node_ids,
                        warnings: output.warnings,
                        revision,
                        summary: format!(
                            "Previewed regenerated composed profile '{}' ({} nodes); not saved",
                            existing.name, output.node_count
                        ),
                    }));
                }
                Ok(ProfileWrite::Apply(
                    Box::new(AppCommand::RegenerateComposedProfile { id: pid }),
                    Box::new(move |backend, res| {
                        let AppCommandOutput::ComposedProfile(composed) = res.output else {
                            return Err(AppError::new(
                                ErrorCode::PlatformFailed,
                                "unexpected response for composed profile regeneration",
                            ));
                        };
                        let node_count = composed.node_count;
                        let sensitive = backend.sensitive_values();
                        let sensitive_refs = sensitive_refs(&sensitive);
                        let (yaml, _, _, _) = crate::config::redact_yaml_str(
                            &composed.yaml,
                            &backend.config.secret,
                            &sensitive_refs,
                            None,
                            usize::MAX,
                        )?;
                        Ok(McpComposeProfileOutput {
                            profile_id: Some(composed.id.as_str().to_owned()),
                            name: composed.name.clone(),
                            dry_run: false,
                            saved: true,
                            node_count,
                            yaml,
                            missing_node_ids: composed.missing_node_ids,
                            warnings: composed.warnings,
                            revision: composed.revision,
                            summary: format!(
                                "Regenerated composed profile '{}' ({}) ({node_count} nodes)",
                                composed.name,
                                composed.id.as_str()
                            ),
                        })
                    }),
                ))
            })();
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::RuleSetsList(reply) => {
            let result = handle_rulesets_list(backend);
            let _ = reply.send(result);
        }
        DaemonMcpTask::RuleSetUpsert { auth, input, reply } => {
            let result = handle_ruleset_upsert(backend, &auth, input);
            if result.is_ok() {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::RuleSetDelete {
            auth,
            id,
            confirmed,
            reply,
        } => {
            let result = handle_ruleset_delete(backend, &auth, &id, confirmed);
            if matches!(&result, Ok(out) if out.deleted) {
                tray_state.invalidate();
            }
            let _ = reply.send(result);
        }
        DaemonMcpTask::GetProfileDetail {
            profile_id,
            name,
            section,
            max_chars,
            reply,
        } => {
            let result = (|| {
                let profile =
                    resolve_profile_target(backend, profile_id.as_deref(), name.as_deref(), true)?;
                let raw_yaml = backend.profiles.yaml(&profile.id)?;
                let parsed = crate::config::parse_yaml_mapping(&raw_yaml)?;
                let (proxy_count, proxy_group_count, rule_count) =
                    crate::config::summarize_yaml_counts(&parsed);
                let limit = clamp_yaml_max_chars(max_chars);
                let sensitive = backend.sensitive_values();
                let sensitive_refs = sensitive_refs(&sensitive);
                let (yaml, yaml_truncated, total_yaml_chars, top_level_keys) = redact_profile_yaml(
                    &parsed,
                    &backend.config.secret,
                    &sensitive_refs,
                    section.as_deref(),
                    limit,
                )?;
                let redact = text_redactor(backend, &sensitive_refs);
                let script = backend.profiles.script(Some(&profile.id))?;
                let (auto_update_enabled, update_interval_minutes) =
                    summarize_update_policy(&profile.update_policy);
                let source_kind: String = profile.kind_str().into();
                Ok(McpProfileDetailOutput {
                    id: profile.id.as_str().to_owned(),
                    name: profile.name,
                    source_kind,
                    is_active: backend.profiles.selected() == Some(&profile.id),
                    auto_update_enabled,
                    update_interval_minutes,
                    updated_at: profile.updated_at,
                    proxy_count,
                    proxy_group_count,
                    rule_count,
                    top_level_keys,
                    yaml,
                    yaml_truncated,
                    total_yaml_chars,
                    script_enabled: script.active.is_some(),
                    script_active: script.active.as_deref().map(&redact),
                    script_has_published: script.published.is_some(),
                    script_draft: redact(&script.draft),
                    script_has_draft: script.has_draft,
                    script_revision: script.revision,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::GetGlobalLayers(reply) => {
            let result = (|| {
                let raw_merge = backend.profiles.merge_yaml()?;
                let global_merge_enabled = backend.profiles.global_merge_enabled();
                let merge_rule_count = backend.profiles.global_pipeline_draft().steps.len();
                let sensitive = backend.sensitive_values();
                let sensitive_refs = sensitive_refs(&sensitive);
                let merge_yaml = crate::config::redact_merge_yaml_str(
                    &raw_merge,
                    &backend.config.secret,
                    &sensitive_refs,
                    DEFAULT_PROFILE_YAML_MAX_CHARS,
                )?;
                let global_script = backend.profiles.script(None)?;
                let network_settings =
                    network_settings_summary_with_refs(backend, &sensitive_refs)?;
                let redact = text_redactor(backend, &sensitive_refs);
                let dns_yaml = network_settings.dns_yaml.clone();
                let undo_history_count = backend.mcp.shared_state().undo_history_count();
                Ok(McpGlobalLayersOutput {
                    merge_yaml,
                    global_merge_enabled,
                    merge_rule_count,
                    global_script_enabled: global_script.active.is_some(),
                    global_script_active: global_script.active.as_deref().map(&redact),
                    global_script_has_published: global_script.published.is_some(),
                    global_script_draft: redact(&global_script.draft),
                    global_script_has_draft: global_script.has_draft,
                    global_script_revision: global_script.revision,
                    dns_yaml,
                    network_settings,
                    undo_history_count,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::PreviewProfileMerged {
            profile_id,
            name,
            section,
            max_chars,
            reply,
        } => {
            let result = (|| {
                let profile =
                    resolve_profile_target(backend, profile_id.as_deref(), name.as_deref(), true)?;
                let effective = backend.profiles.effective_value_ephemeral(&profile.id)?;
                let (proxy_count, proxy_group_count, rule_count) =
                    crate::config::summarize_yaml_counts(&effective);
                let limit = clamp_yaml_max_chars(max_chars);
                let sensitive = backend.sensitive_values();
                let sensitive_refs = sensitive_refs(&sensitive);
                let (merged_yaml, yaml_truncated, total_yaml_chars, top_level_keys) =
                    redact_profile_yaml(
                        &effective,
                        &backend.config.secret,
                        &sensitive_refs,
                        section.as_deref(),
                        limit,
                    )?;
                let redact = text_redactor(backend, &sensitive_refs);
                let (mihomo_valid, mihomo_validation_error) =
                    match backend.validate_compiled_offline(&effective) {
                        Ok(()) => (true, None),
                        Err(err) => (false, Some(redact(&err.message))),
                    };
                let source_kind: String = profile.kind_str().into();
                Ok(McpMergedProfilePreviewOutput {
                    profile_id: profile.id.as_str().to_owned(),
                    profile_name: profile.name,
                    source_kind,
                    is_active: backend.profiles.selected() == Some(&profile.id),
                    proxy_count,
                    proxy_group_count,
                    rule_count,
                    top_level_keys,
                    mihomo_valid,
                    mihomo_validation_error,
                    merged_yaml,
                    yaml_truncated,
                    total_yaml_chars,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::PreviewScript {
            scope,
            profile_id,
            script,
            enabled,
            reply,
        } => {
            let result = (|| {
                if enabled && script.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "script must not be empty when enabled is true",
                    ));
                }
                let target = if scope == "profile" {
                    resolve_profile_target(backend, profile_id.as_deref(), None, false)?
                } else {
                    resolve_global_script_preview_profile(backend, profile_id.as_deref())?
                };
                let scope_id = if scope == "profile" {
                    Some(&target.id)
                } else {
                    None
                };
                let sensitive = backend.sensitive_values();
                let sensitive_refs = sensitive_refs(&sensitive);
                let redact = text_redactor(backend, &sensitive_refs);
                let before_value = crate::config::redact_yaml_value(
                    &backend.profiles.effective_value_ephemeral(&target.id)?,
                );
                let preview = backend
                    .profiles
                    .preview_script_state_redacted_ephemeral(
                        scope_id,
                        &target.id,
                        enabled.then_some(script.as_str()),
                    )
                    .map_err(|err| AppError::new(err.code, redact(&err.message)))?;
                let after_value = crate::config::redact_yaml_value(
                    &crate::config::parse_yaml_mapping(&preview.yaml)?,
                );
                let mihomo_candidate =
                    crate::config::sanitize_redacted_value_for_mihomo_check(&after_value);
                let (mihomo_valid, mihomo_validation_error) =
                    match backend.validate_compiled_offline(&mihomo_candidate) {
                        Ok(()) => (true, None),
                        Err(err) => (false, Some(redact(&err.message))),
                    };
                let diff = compute_script_diff_summary(
                    &before_value,
                    &after_value,
                    &backend.config.secret,
                    &sensitive_refs,
                );
                let mut warnings = Vec::new();
                if let Some(ref err_msg) = mihomo_validation_error {
                    warnings.push(format!("Mihomo 校验失败：{err_msg}"));
                }
                if diff.proxy_count_before > 0 && diff.proxy_count_after == 0 {
                    warnings.push("脚本执行后 proxies 为空，可能导致所有代理节点不可用。".into());
                }
                if diff.rule_count_before > 0 && diff.rule_count_after == 0 {
                    warnings.push("脚本执行后 rules 为空。".into());
                }
                if diff.changed_top_level_keys.is_empty() {
                    warnings.push("脚本未对合并后的配置产生任何变更。".into());
                }
                let console_logs = preview.logs.into_iter().map(|line| redact(&line)).collect();
                Ok(McpPreviewScriptOutput {
                    scope,
                    profile_id: target.id.as_str().to_owned(),
                    profile_name: target.name,
                    enabled,
                    mihomo_valid,
                    mihomo_validation_error,
                    console_logs,
                    warnings,
                    diff,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::CreateLocalProfile {
            auth,
            name,
            yaml,
            activate,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let trimmed_name = name.trim();
                if trimmed_name.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "profile name must not be empty",
                    ));
                }
                let resolved_yaml = crate::config::restore_and_validate_profile_yaml(None, &yaml)?;
                let parsed = crate::config::parse_yaml_mapping(&resolved_yaml)?;
                let (proxy_count, proxy_group_count, rule_count) =
                    crate::config::summarize_yaml_counts(&parsed);
                let id = generate_unique_profile_id(backend, trimmed_name)?;
                let compiled = backend.profiles.validate_agent_create_local_profile(
                    &id,
                    trimmed_name,
                    &resolved_yaml,
                    activate,
                )?;
                backend.validate_compiled_offline(&compiled)?;
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let previous_selected = backend.profiles.selected().cloned();
                let now = current_unix_timestamp();
                let profile = Profile::new(
                    id.clone(),
                    trimmed_name,
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    now,
                    None,
                )?;
                backend.profiles.import(profile, &resolved_yaml)?;
                let mut activated = false;
                if activate {
                    if let Err(err) = execute_profile_write_via_pipeline(
                        backend,
                        AppCommand::SelectProfile { id: id.clone() },
                    ) {
                        let _ = backend.profiles.delete(&id);
                        return Err(err);
                    }
                    activated = true;
                }
                backend.refresh_sensitive_values();
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                let after_fingerprint =
                    compute_create_local_profile_fingerprint(backend, &id)?.unwrap_or_default();
                let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                    "create_local_profile",
                    id.as_str(),
                    format!("Created local profile '{trimmed_name}'"),
                    after_fingerprint,
                    McpUndoPayload::CreateLocalProfile {
                        profile_id: id.clone(),
                        profile_name: trimmed_name.to_owned(),
                        previous_selected,
                    },
                );
                Ok(McpCreateLocalProfileOutput {
                    profile_id: id.as_str().to_owned(),
                    name: trimmed_name.to_owned(),
                    activated,
                    proxy_count,
                    proxy_group_count,
                    rule_count,
                    snapshot_id,
                    summary: if activated {
                        format!("Created and activated local profile '{trimmed_name}'")
                    } else {
                        format!("Created local profile '{trimmed_name}'")
                    },
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::UpdateProfileYaml {
            auth,
            profile_id,
            yaml,
            allow_remote_overwrite,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let profile =
                    resolve_profile_target(backend, Some(profile_id.as_str()), None, false)?;
                let source_kind = profile.kind_str().to_owned();
                if matches!(profile.source, ProfileSource::Remote { .. }) && !allow_remote_overwrite
                {
                    return Ok(ProfileWrite::Immediate(McpUpdateProfileYamlOutput {
                        applied: false,
                        needs_confirmation: true,
                        recommended_tool: Some("verge_set_profile_script".into()),
                        impact_warning: Some(
                            "这是远程订阅配置，下次自动更新会覆盖直接修改的 YAML。建议优先改用配置脚本 `verge_set_profile_script` 或全局覆写。如果用户确认仍要直接修改订阅 YAML，请向用户确认后传入 `allow_remote_overwrite: true` 重新调用。"
                                .into(),
                        ),
                        profile_id: profile.id.as_str().to_owned(),
                        profile_name: profile.name,
                        source_kind,
                        reloaded: false,
                        snapshot_id: None,
                        summary: "Remote subscription profile: soft guidance to prefer verge_set_profile_script"
                            .into(),
                    }));
                }
                let previous_yaml = backend.profiles.yaml(&profile.id)?;
                let resolved_yaml =
                    crate::config::restore_and_validate_profile_yaml(Some(&previous_yaml), &yaml)?;
                let compiled = backend
                    .profiles
                    .validate_agent_profile_yaml_write(&profile.id, &resolved_yaml)?;
                // The rule worker validates the exact runtime output for an active composition.
                if !profile.is_composed()
                    || backend.engine.is_none()
                    || backend.profiles.selected() != Some(&profile.id)
                {
                    backend.validate_compiled_offline(&compiled)?;
                }

                backend.mcp.shared_state().revalidate_write(&auth)?;
                let is_active = backend.profiles.selected() == Some(&profile.id);
                let reloaded = is_active && backend.engine.is_some();
                Ok(ProfileWrite::Apply(
                    Box::new(AppCommand::UpdateProfileYaml {
                        id: profile.id.clone(),
                        yaml: resolved_yaml,
                    }),
                    Box::new(move |backend, res| {
                        backend.refresh_sensitive_values();
                        let after_fingerprint =
                            compute_profile_yaml_fingerprint(backend, &profile.id)?
                                .unwrap_or_default();
                        let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                            "profile_yaml",
                            profile.id.as_str(),
                            format!("Updated YAML of profile '{}'", profile.name),
                            after_fingerprint,
                            McpUndoPayload::ProfileYaml {
                                profile_id: profile.id.clone(),
                                profile_name: profile.name.clone(),
                                previous_yaml,
                            },
                        );
                        let impact_warning = match &profile.source {
                            ProfileSource::Remote { .. } => Some(
                                "已直接覆写远程订阅 YAML；下次远程订阅刷新时可能会覆盖此次修改。"
                                    .into(),
                            ),
                            ProfileSource::Composed => Some(
                                "已直接覆写组合配置的 source.yaml（不会修改 composed.yaml 配方）；下次重新生成该组合配置时会覆盖此次手工修改并轮转保留 previous.yaml。"
                                    .into(),
                            ),
                            ProfileSource::Local => None,
                        };
                        Ok(McpUpdateProfileYamlOutput {
                            applied: true,
                            needs_confirmation: false,
                            recommended_tool: None,
                            impact_warning,
                            profile_id: profile.id.as_str().to_owned(),
                            profile_name: profile.name,
                            source_kind,
                            reloaded,
                            snapshot_id,
                            summary: res.summary,
                        })
                    }),
                ))
            })();
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::SetProfileScript {
            auth,
            profile_id,
            script,
            enabled,
            reply,
        } => {
            let result = handle_set_script(
                backend,
                server,
                tray_state,
                &auth,
                Some(&profile_id),
                script,
                enabled,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::SetGlobalScript {
            auth,
            script,
            enabled,
            reply,
        } => {
            let result =
                handle_set_script(backend, server, tray_state, &auth, None, script, enabled);
            let _ = reply.send(result);
        }
        DaemonMcpTask::SetScriptEnabled {
            auth,
            scope,
            profile_id,
            enabled,
            reply,
        } => {
            let result = handle_set_script_enabled(
                backend,
                server,
                tray_state,
                &auth,
                &scope,
                profile_id.as_deref(),
                enabled,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::SaveScriptDraft {
            auth,
            scope,
            profile_id,
            script,
            reply,
        } => {
            let result = handle_save_script_draft(
                backend,
                server,
                tray_state,
                &auth,
                &scope,
                profile_id.as_deref(),
                script,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::PublishScriptDraft {
            auth,
            scope,
            profile_id,
            script,
            expected_revision,
            reply,
        } => {
            let result = handle_publish_script_draft(
                backend,
                server,
                tray_state,
                &auth,
                &scope,
                profile_id.as_deref(),
                script,
                expected_revision,
            );
            let _ = reply.send(result);
        }
        DaemonMcpTask::UpdateProfileMeta {
            auth,
            profile_id,
            name,
            auto_update_enabled,
            update_interval_minutes,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                if name.is_none()
                    && auto_update_enabled.is_none()
                    && update_interval_minutes.is_none()
                {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "specify at least one of name, auto_update_enabled, or update_interval_minutes",
                    ));
                }
                let previous =
                    resolve_profile_target(backend, Some(profile_id.as_str()), None, false)?;
                let next_name = match name {
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            return Err(AppError::new(
                                ErrorCode::InvalidInput,
                                "profile name must not be empty",
                            ));
                        }
                        trimmed.to_owned()
                    }
                    None => previous.name.clone(),
                };
                let next_policy = resolve_next_update_policy(
                    &previous.source,
                    &previous.update_policy,
                    auto_update_enabled,
                    update_interval_minutes,
                )?;
                let now = current_unix_timestamp();
                backend.execute_script_command(
                    AppCommand::UpdateProfileDetails {
                        id: previous.id.clone(),
                        name: next_name.clone(),
                        source: previous.source.clone(),
                        update_policy: next_policy.clone(),
                        user_agent: previous.user_agent.clone(),
                    },
                    now,
                )?;
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                let after_fingerprint =
                    compute_profile_meta_fingerprint(backend, &previous.id)?.unwrap_or_default();
                let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                    "profile_meta",
                    previous.id.as_str(),
                    format!("Updated metadata of profile '{}'", previous.name),
                    after_fingerprint,
                    McpUndoPayload::ProfileMeta {
                        previous_profile: previous.clone(),
                    },
                );
                let (auto_enabled, interval_minutes) = summarize_update_policy(&next_policy);
                Ok(McpUpdateProfileMetaOutput {
                    profile_id: previous.id.as_str().to_owned(),
                    name: next_name.clone(),
                    source_kind: previous.kind_str().into(),
                    auto_update_enabled: auto_enabled,
                    update_interval_minutes: interval_minutes,
                    snapshot_id,
                    summary: format!("Updated metadata for profile '{next_name}'"),
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::DeleteProfile {
            auth,
            profile_id,
            confirmed,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let profile =
                    resolve_profile_target(backend, Some(profile_id.as_str()), None, false)?;
                let source_kind = profile.kind_str().to_owned();
                if backend.profiles.selected() == Some(&profile.id) {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Cannot delete the currently active profile; switch to another profile first.",
                    ));
                }
                let is_only_profile = backend.profiles.list().len() <= 1;
                let warning = if is_only_profile {
                    format!(
                        "将永久删除唯一的配置「{}」({})，删除后 Verge 将无可用配置，且无法通过 verge_revert_last_change 回滚恢复。请先向用户确认后再传入 confirmed: true 重新调用。",
                        profile.name,
                        profile.id.as_str()
                    )
                } else {
                    format!(
                        "将永久删除配置「{}」({}) 及其本地副本，且无法通过 verge_revert_last_change 回滚恢复。请先向用户确认后再传入 confirmed: true 重新调用。",
                        profile.name,
                        profile.id.as_str()
                    )
                };
                let changes_summary = vec![format!(
                    "永久删除 {} 配置「{}」({})",
                    source_kind,
                    profile.name,
                    profile.id.as_str()
                )];
                if !confirmed {
                    return Ok(McpDeleteProfileOutput {
                        deleted: false,
                        needs_confirmation: true,
                        risk: "destructive".into(),
                        profile_id: profile.id.as_str().to_owned(),
                        profile_name: profile.name,
                        source_kind,
                        impact_warning: Some(warning),
                        changes_summary,
                        summary: "Confirmation required before permanently deleting profile".into(),
                    });
                }
                backend.profiles.delete(&profile.id)?;
                backend.refresh_sensitive_values();
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                Ok(McpDeleteProfileOutput {
                    deleted: true,
                    needs_confirmation: false,
                    risk: "destructive".into(),
                    profile_id: profile.id.as_str().to_owned(),
                    profile_name: profile.name.clone(),
                    source_kind,
                    impact_warning: None,
                    changes_summary,
                    summary: format!("Permanently deleted profile '{}'", profile.name),
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::UpdateNetworkSettings { auth, input, reply } => {
            let result = handle_update_network_settings(backend, tray_state, &auth, input);
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id,
            reply,
        } => {
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            let entry = match backend
                .mcp
                .shared_state()
                .get_undo_snapshot(snapshot_id.as_deref())
            {
                Some(entry) => entry,
                None => {
                    let _ = reply.send(Err(AppError::new(
                        ErrorCode::NotFound,
                        match snapshot_id {
                            Some(id) => {
                                format!("Undo snapshot '{id}' not found or already evicted")
                            }
                            None => "No AI change snapshots available to revert".into(),
                        },
                    )));
                    return;
                }
            };
            if let McpUndoPayload::SystemProxy {
                previous_settings,
                previous_enabled,
            } = entry.payload.clone()
            {
                start_revert_system_proxy_job(
                    backend,
                    event_tx,
                    auth,
                    entry.id,
                    entry.change_kind,
                    entry.target,
                    entry.after_fingerprint,
                    previous_settings,
                    previous_enabled,
                    reply,
                );
                return;
            }
            if matches!(
                &entry.payload,
                McpUndoPayload::TapRuleset { .. } | McpUndoPayload::TapCaptureConfig { .. }
            ) {
                backend.reap_tap_if_exited();
                if let Err(error) = backend.tap.require_regular() {
                    let _ = reply.send(Err(error));
                    return;
                }
            }
            if let McpUndoPayload::TapRuleset { previous_ruleset } = entry.payload.clone() {
                let rules = backend.tap_rules_handle();
                let shared_state = backend.mcp.shared_state();
                thread::spawn(move || {
                    let result = rules.with_locked_rules(|tap_dir, live_ref| {
                        shared_state.revalidate_write(&auth)?;
                        let current = crate::tap::rules::load_tap_rules_locked(tap_dir, live_ref)
                            .map_err(sanitize_tap_mcp_error)?;
                        let current_fp = sha256_json("tap_ruleset:v1", &current)?;
                        if current_fp != entry.after_fingerprint {
                            return Err(AppError::new(
                                ErrorCode::Conflict,
                                format!(
                                    "Cannot revert snapshot '{}' ({}): target '{}' has changed since the AI write",
                                    entry.id, entry.change_kind, entry.target
                                ),
                            ));
                        }
                        shared_state.revalidate_write(&auth)?;
                        let _ = crate::tap::rules::save_tap_rules_locked(
                            tap_dir,
                            live_ref,
                            &previous_ruleset,
                        )
                        .map_err(sanitize_tap_mcp_error)?;
                        let remaining_snapshots = shared_state.remove_undo_snapshot(&entry.id);
                        Ok(McpRevertChangeOutput {
                            reverted: true,
                            snapshot_id: entry.id,
                            change_kind: entry.change_kind,
                            target: entry.target,
                            remaining_snapshots,
                            summary: "Reverted MitM Whistle ruleset to previous snapshot".into(),
                        })
                    });
                    let _ = reply.send(result);
                });
                return;
            }
            let command = match &entry.payload {
                McpUndoPayload::NetworkSettings { previous_core, .. }
                    if super::rule_job::recovering_port(backend) =>
                {
                    Some(AppCommand::UpdateCoreNetworkSettings {
                        settings: previous_core.clone(),
                    })
                }
                McpUndoPayload::TailscaleSettings { previous_tailscale }
                    if super::rule_job::recovering_port(backend) =>
                {
                    let mut settings = match backend.profiles.network_settings() {
                        Ok(current) => current,
                        Err(error) => {
                            let _ = reply.send(Err(error));
                            return;
                        }
                    };
                    *settings.tailscale = previous_tailscale.clone();
                    Some(AppCommand::UpdateCoreNetworkSettings { settings })
                }
                McpUndoPayload::ProfileYaml {
                    profile_id,
                    previous_yaml,
                    ..
                } => Some(AppCommand::UpdateProfileYaml {
                    id: profile_id.clone(),
                    yaml: previous_yaml.clone(),
                }),
                McpUndoPayload::CreateLocalProfile {
                    profile_id,
                    previous_selected: Some(previous),
                    ..
                } if backend.profiles.selected() == Some(profile_id) => {
                    Some(AppCommand::SelectProfile {
                        id: previous.clone(),
                    })
                }
                _ => None,
            };
            if let Some(command) =
                command.filter(|command| super::rule_job::required(backend, command))
            {
                let prepared = check_undo_target(backend, &entry).map(|()| {
                    ProfileWrite::Apply(
                        Box::new(command),
                        Box::new(move |backend, _| {
                            let summary = match &entry.payload {
                                McpUndoPayload::NetworkSettings {
                                    previous_core,
                                    previous_system_proxy_enabled,
                                    previous_tun_enabled,
                                } => {
                                    apply_network_settings_transactional(
                                        backend,
                                        previous_core,
                                        *previous_system_proxy_enabled,
                                        *previous_tun_enabled,
                                    )?;
                                    "Reverted network settings to previous snapshot".into()
                                }
                                McpUndoPayload::TailscaleSettings { .. } => {
                                    "Reverted Tailscale settings to previous snapshot".into()
                                }
                                McpUndoPayload::ProfileYaml { profile_name, .. } => {
                                    format!("Reverted YAML of profile '{profile_name}'")
                                }
                                McpUndoPayload::CreateLocalProfile {
                                    profile_id,
                                    profile_name,
                                    ..
                                } => {
                                    backend.profiles.delete(profile_id)?;
                                    backend.refresh_sensitive_values();
                                    format!("Reverted creation of local profile '{profile_name}'")
                                }
                                _ => unreachable!(),
                            };
                            Ok(finish_undo(backend, entry, summary))
                        }),
                    )
                });
                dispatch_profile_write(
                    backend, server, tray_state, event_tx, auth, reply, prepared,
                );
                return;
            }
            let result = handle_revert_last_change(backend, server, tray_state, &auth, entry);
            let _ = reply.send(result);
        }
        DaemonMcpTask::GetSystemProxy(reply) => {
            spawn_get_system_proxy(backend, reply);
        }
        DaemonMcpTask::UpdateSystemProxy { auth, input, reply } => {
            handle_update_system_proxy_task(backend, event_tx, auth, input, reply);
        }
        DaemonMcpTask::GetAutomation(reply) => {
            let _ = reply.send(Ok(build_automation_output(backend)));
        }
        DaemonMcpTask::UpdateAutomation { auth, input, reply } => {
            let result = handle_update_automation(backend, tray_state, &auth, input);
            let _ = reply.send(result);
        }
        DaemonMcpTask::RevertFailover {
            auth,
            event_id,
            reply,
        } => {
            let result = handle_revert_failover(backend, server, tray_state, &auth, event_id);
            let _ = reply.send(result);
        }
        DaemonMcpTask::UpdateTailscaleSettings { auth, input, reply } => {
            let result = handle_update_tailscale_settings(backend, tray_state, &auth, input);
            dispatch_profile_write(backend, server, tray_state, event_tx, auth, reply, result);
        }
        DaemonMcpTask::GetAppSettings(reply) => {
            let snapshot = backend.settings_snapshot();
            let core_network = backend.profiles.network_settings().ok();
            let external_controller = external_controller_summary(core_network.as_ref());
            let desktop_capabilities = Some(format_desktop_capabilities(backend));
            let global_hotkey_status = Some(format_global_hotkey_status(backend));
            let helper_config = backend.config.clone();
            let sensitive = backend.sensitive_values();
            let secret = backend.config.secret.clone();
            thread::spawn(move || {
                let helper_status = format_helper_status(
                    super::tun::helper_status_for_config(&helper_config),
                    &secret,
                    &sensitive,
                );
                let out = build_app_settings_output(
                    snapshot,
                    helper_status,
                    external_controller,
                    desktop_capabilities,
                    global_hotkey_status,
                );
                let _ = reply.send(Ok(out));
            });
        }
        DaemonMcpTask::UpdateAppSettings { auth, input, reply } => {
            let result = handle_update_app_settings(backend, server, tray_state, &auth, input);
            let _ = reply.send(result);
        }
        DaemonMcpTask::CheckAppUpdate(reply) => {
            let channel = backend.settings.get().update_channel;
            let channel_label = format_update_channel(channel).to_owned();
            let proxy = backend.local_proxy_url();
            thread::spawn(move || {
                let result = super::updates::check_app(channel, proxy)
                .map(|status| McpAppUpdateStatusOutput {
                    channel: channel_label,
                    current_version: status.current_version,
                    latest_version: status.latest_version,
                    update_available: status.update_available,
                    asset_url: status.asset_url,
                    note: "Read-only version check; downloading or installing updates must be triggered manually in Verge Settings."
                        .into(),
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::UpdateGeoData {
            auth,
            kind,
            confirmed,
            reply,
        } => {
            let parsed = match parse_geodata_kind(&kind) {
                Ok(parsed) => parsed,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let (geo_kind, kind_label) = parsed;
            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            if !confirmed {
                let _ = reply.send(Ok(McpUpdateGeoDataOutput {
                    updated: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    kind: kind_label.into(),
                    impact_warning: Some(
                        "更新 Geo 数据库会短暂重载内核并可能中断当前连接。请向用户确认后再传入 confirmed: true 重新调用。"
                            .into(),
                    ),
                    changes_summary: vec![format!(
                        "下载官方 GeoData ({kind_label}) 并重载 Mihomo 内核"
                    )],
                    summary: "Confirmation required before updating GeoData and reloading Mihomo core"
                        .into(),
                }));
                return;
            }
            if backend.optimization.verifying() {
                let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
                return;
            }
            if backend.geo_job_running {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::Conflict,
                    "A Geo update is already running",
                )));
                return;
            }
            if backend.profiles.selected().is_none() {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::NotFound,
                    "select a profile before updating Geo data",
                )));
                return;
            }
            if backend.engine.is_none() {
                let _ = reply.send(Err(backend.runtime_unavailable()));
                return;
            }
            let paths = backend.config.paths();
            let (asset, _) = match crate::application::geodata::geo_asset(
                geo_kind,
                &paths.mihomo_work_dir(),
            ) {
                Ok(res) => res,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            backend.geo_job_running = true;
            let staging = paths.updates_dir().join("geodata");
            let local_proxy = backend.local_proxy_url();
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let result = super::geo_download_fetcher(local_proxy).and_then(|mut fetcher| {
                    crate::application::geodata::download_geo_candidate(
                        &mut fetcher,
                        asset,
                        &staging,
                    )
                });
                let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                    DaemonMcpCommit::ApplyGeoData {
                        auth,
                        kind: geo_kind,
                        kind_label,
                        asset: asset.to_owned(),
                        result,
                        reply,
                    },
                )));
            });
        }
        DaemonMcpTask::TapReadInstance {
            auth,
            expected,
            reply,
        } => {
            backend.reap_tap_if_exited();
            let result = backend
                .mcp
                .shared_state()
                .revalidate_read(&auth)
                .and_then(|()| backend.tap.authorize_instance(&auth, expected.as_deref()));
            let _ = reply.send(result);
        }
        DaemonMcpTask::TapStatus(reply) => {
            let status = backend.tap_status();
            if let (Some(addr), Some(token)) = (&status.api_addr, &status.ui_token) {
                let addr = addr.clone();
                let token = token.clone();
                thread::spawn(move || {
                    let result = crate::tap::client::TapClient::new(addr, token)
                        .and_then(|client| client.status())
                        .map(|live| mcp_tap_status(status, Some(live)))
                        .map_err(sanitize_tap_mcp_error);
                    let _ = reply.send(result);
                });
            } else {
                let _ = reply.send(Ok(mcp_tap_status(status, None)));
            }
        }
        DaemonMcpTask::TapListFlows {
            limit,
            cursor,
            host,
            kind,
            reply,
        } => {
            backend.reap_tap_if_exited();
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Err(tap_not_running_error()));
                return;
            };
            thread::spawn(move || {
                let filter = crate::tap::TapFlowFilter {
                    host,
                    path: None,
                    method: None,
                    status: None,
                    keyword: None,
                    kind,
                    limit: Some(limit),
                    cursor,
                };
                let result = crate::tap::client::TapClient::new(api_addr, ui_token)
                    .and_then(|client| client.list_flow_metadata(&filter))
                    .map(|page| McpTapFlowsOutput {
                        flows: page.flows.iter().map(sanitize_tap_flow_summary).collect(),
                        next_cursor: page.next_cursor,
                        commit_seq: page.commit_seq,
                    })
                    .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapWaitEndpoint(reply) => {
            backend.reap_tap_if_exited();
            let _ = reply.send(
                backend
                    .tap
                    .api_credentials()
                    .ok_or_else(tap_not_running_error),
            );
        }
        DaemonMcpTask::TapGetFlow { id, reply } => {
            backend.reap_tap_if_exited();
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Err(tap_not_running_error()));
                return;
            };
            thread::spawn(move || {
                let result = crate::tap::client::TapClient::new(api_addr, ui_token)
                    .and_then(|client| {
                        if client.status()?.diagnostics {
                            let summary: McpTapFlowSummary = client.get_flow_metadata(id)?;
                            if summary.id != id {
                                return Err(AppError::new(
                                    ErrorCode::CoreUnavailable,
                                    "Mismatched flow",
                                ));
                            }
                            return Ok(summary);
                        }
                        let detail = client.get_flow(id)?;
                        if detail.summary.id != id {
                            return Err(AppError::new(
                                ErrorCode::CoreUnavailable,
                                "Mismatched flow",
                            ));
                        }
                        let mut summary = sanitize_tap_flow_summary(&detail.summary);
                        summary.upstream_protocol = detail.upstream_protocol;
                        summary.error = detail
                            .error
                            .filter(|v| !v.is_empty())
                            .map(|_| "request failed".into());
                        Ok(summary)
                    })
                    .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapGetConfig(reply) => {
            let base = build_mcp_tap_config_output(backend);
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Ok(base));
                return;
            };
            thread::spawn(move || {
                let result = crate::tap::client::TapClient::new(api_addr, ui_token)
                    .and_then(|client| client.status())
                    .map(|status| McpTapConfigOutput {
                        paused: status.paused,
                        ..base
                    })
                    .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapUpdateScope { auth, input, reply } => {
            backend.reap_tap_if_exited();
            if let Err(error) = backend.tap.require_regular() {
                let _ = reply.send(Err(error));
                return;
            }

            let result = handle_tap_update_scope(backend, tray_state, &auth, input);
            let _ = reply.send(result);
        }
        DaemonMcpTask::TapControl { auth, args, reply } => {
            handle_tap_control_task(backend, tray_state, &auth, args, reply);
        }
        DaemonMcpTask::TapInspectFlow { args, reply } => {
            backend.reap_tap_if_exited();
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Err(tap_not_running_error()));
                return;
            };
            thread::spawn(move || {
                let result = crate::tap::client::TapClient::new(api_addr, ui_token)
                    .and_then(|client| inspect_tap_flow(&client, &args))
                    .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapGetRules(reply) => {
            backend.reap_tap_if_exited();
            if let Err(error) = backend.tap.require_regular() {
                let _ = reply.send(Err(error));
                return;
            }
            let rules = backend.tap_rules_handle();
            thread::spawn(move || {
                let result = rules
                    .get_rules()
                    .map(tap_ruleset_to_mcp)
                    .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapUpdateRules { auth, input, reply } => {
            backend.reap_tap_if_exited();
            if let Err(error) = backend.tap.require_regular() {
                let _ = reply.send(Err(error));
                return;
            }

            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            if let Some(ref values) = input.values
                && values.values().any(|v| v.trim() == "[REDACTED]")
            {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "tap_update_rules rejected '[REDACTED]' placeholder in values; omit 'values' to keep existing variables or supply real values",
                )));
                return;
            }
            let rules = backend.tap_rules_handle();
            let shared_state = backend.mcp.shared_state();
            thread::spawn(move || {
                let result = rules.with_locked_rules(|tap_dir, live_ref| {
                    shared_state.revalidate_write(&auth)?;
                    let previous_ruleset =
                        crate::tap::rules::load_tap_rules_locked(tap_dir, live_ref)
                            .map_err(sanitize_tap_mcp_error)?;
                    let next_ruleset = crate::tap::TapRuleset {
                        groups: input
                            .groups
                            .into_iter()
                            .map(|group| crate::tap::TapRuleGroup {
                                id: group.id,
                                name: group.name,
                                enabled: group.enabled,
                                source: group.source,
                            })
                            .collect(),
                        values: input
                            .values
                            .unwrap_or_else(|| previous_ruleset.values.clone()),
                        breakpoints: input
                            .breakpoints
                            .map(|items| {
                                items
                                    .into_iter()
                                    .map(|bp| crate::tap::TapBreakpointRule {
                                        id: bp.id,
                                        pattern: bp.pattern,
                                        stage: bp.stage.trim().to_ascii_lowercase(),
                                        enabled: bp.enabled,
                                    })
                                    .collect()
                            })
                            .unwrap_or_else(|| previous_ruleset.breakpoints.clone()),
                    };
                    shared_state.revalidate_write(&auth)?;
                    let applied =
                        crate::tap::rules::save_tap_rules_locked(tap_dir, live_ref, &next_ruleset)
                            .map_err(sanitize_tap_mcp_error)?;
                    let after_fingerprint = sha256_json("tap_ruleset:v1", &applied)?;
                    let group_count = applied.groups.len();
                    let bp_count = applied.breakpoints.len();
                    let snapshot_id = shared_state.push_undo_snapshot(
                        "tap_rules",
                        "tap_rules",
                        format!(
                            "Updated MitM ruleset ({group_count} groups, {bp_count} breakpoints)"
                        ),
                        after_fingerprint,
                        McpUndoPayload::TapRuleset { previous_ruleset },
                    );
                    Ok(McpTapUpdateRulesOutput {
                        applied: true,
                        ruleset: tap_ruleset_to_mcp(applied),
                        snapshot_id,
                        summary: format!(
                            "Updated MitM rules ({group_count} groups, {bp_count} breakpoints)"
                        ),
                    })
                });
                let _ = reply.send(result);
            });
        }
        DaemonMcpTask::TapCompose { auth, input, reply } => {
            backend.reap_tap_if_exited();
            if let Err(error) = backend.tap.require_regular() {
                let _ = reply.send(Err(error));
                return;
            }

            if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
                let _ = reply.send(Err(err));
                return;
            }
            let confirmed = input.confirmed.unwrap_or(false);
            if !confirmed {
                let _ = reply.send(Ok(McpTapComposeOutput {
                    sent: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    impact_warning: Some(
                        "将通过 MitM 抓包代理主动发起一次 HTTP/HTTPS 网络请求。请向用户确认目标后传入 confirmed: true 重新调用。"
                            .into(),
                    ),
                    flow_id: None,
                    summary: "Confirmation required before composing HTTP request via MitM proxy"
                        .into(),
                }));
                return;
            }
            backend.reap_tap_if_exited();
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Err(tap_not_running_error()));
                return;
            };
            let shared_state = backend.mcp.shared_state();
            thread::spawn(move || {
                let result = (|| {
                    shared_state.revalidate_write(&auth)?;
                    let client = crate::tap::client::TapClient::new(api_addr, ui_token)
                        .map_err(sanitize_tap_mcp_error)?;
                    let req = crate::tap::TapComposeRequest {
                        url: input.url,
                        method: input.method,
                        headers: input.headers,
                        body: input.body,
                    };
                    let resp = client.compose(&req).map_err(sanitize_tap_mcp_error)?;
                    Ok(McpTapComposeOutput {
                        sent: true,
                        needs_confirmation: false,
                        risk: "high".into(),
                        impact_warning: None,
                        flow_id: Some(resp.flow_id),
                        summary: format!(
                            "Composed HTTP request via MitM proxy (flow #{})",
                            resp.flow_id
                        ),
                    })
                })();
                let _ = reply.send(result);
            });
        }
    }
}

fn tap_not_running_error() -> AppError {
    AppError::new(ErrorCode::Conflict, "MitM capture is not running")
}

const TAP_PAGINATION_REQUIRES_UPDATE_MSG: &str = "Update verge-tapd: sanitized section pagination requires a newer verge-tapd with diagnostics support";
const TAP_WAIT_REQUIRES_UPDATE_MSG: &str =
    "Update verge-tapd: event waiting requires a newer verge-tapd with diagnostics support";

pub(crate) fn sanitize_tap_mcp_error(error: AppError) -> AppError {
    if matches!(
        error.message.as_str(),
        TAP_PAGINATION_REQUIRES_UPDATE_MSG | TAP_WAIT_REQUIRES_UPDATE_MSG
    ) {
        return error;
    }
    let message = match error.code {
        ErrorCode::NotFound => "MitM captured flow not found",
        ErrorCode::InvalidInput => "Invalid MitM request parameters",
        ErrorCode::PermissionDenied => "MitM sidecar authorization failed",
        ErrorCode::Conflict => "MitM capture is not running",
        ErrorCode::RequestTimeout => "MitM sidecar request timed out",
        ErrorCode::StorageFailed => "Failed to read or write MitM data",
        _ => "MitM sidecar is unavailable",
    };
    AppError::new(error.code, message)
}

fn mcp_tap_status(
    session: crate::tap::TapSessionStatus,
    live: Option<crate::tap::TapStatusResponse>,
) -> McpTapStatusOutput {
    let config = session
        .temporary_config
        .as_deref()
        .unwrap_or(&session.config);
    let diagnostics_capability = live.as_ref().map_or(session.diagnostics_capability, |s| {
        crate::tap::TapDiagnosticsCapability::from_status_flag(s.diagnostics)
    });
    McpTapStatusOutput {
        instance_id: session.instance_id,
        diagnosis: session.diagnosis,
        running: live.as_ref().is_some_and(|s| s.running),
        paused: live.as_ref().is_some_and(|s| s.paused),
        ca_trusted: session.ca_trusted,
        core_version: session.version,
        diagnostics_capability,
        compatibility_hint: crate::mcp::backend::tap_diagnostics_compatibility_hint(
            diagnostics_capability,
        ),
        capture_count: live.as_ref().map_or(0, |s| s.capture_count),
        commit_seq: live.as_ref().map_or(0, |s| s.commit_seq),
        proxy_addr: live.map(|s| s.proxy_addr).filter(|a| !a.is_empty()),
        scope_mode: format_tap_scope_mode(config.scope_mode).into(),
    }
}

fn format_tap_scope_mode(mode: crate::tap::TapScopeMode) -> &'static str {
    match mode {
        crate::tap::TapScopeMode::Targeted => "targeted",
        crate::tap::TapScopeMode::AllHttp => "all_http",
    }
}

fn parse_tap_scope_mode(raw: &str) -> Result<crate::tap::TapScopeMode, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "targeted" => Ok(crate::tap::TapScopeMode::Targeted),
        "all_http" => Ok(crate::tap::TapScopeMode::AllHttp),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unsupported scope_mode '{other}'; expected 'targeted' or 'all_http'"),
        )),
    }
}

fn format_tap_upstream_mode(mode: crate::tap::TapUpstreamMode) -> &'static str {
    match mode {
        crate::tap::TapUpstreamMode::MihomoLoopback => "mihomo_loopback",
        crate::tap::TapUpstreamMode::Direct => "direct",
    }
}

fn parse_tap_upstream_mode(raw: &str) -> Result<crate::tap::TapUpstreamMode, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mihomo_loopback" => Ok(crate::tap::TapUpstreamMode::MihomoLoopback),
        "direct" => Ok(crate::tap::TapUpstreamMode::Direct),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unsupported upstream_mode '{other}'; expected 'mihomo_loopback' or 'direct'"),
        )),
    }
}

fn tap_ruleset_to_mcp(ruleset: crate::tap::TapRuleset) -> McpTapRulesetOutput {
    McpTapRulesetOutput {
        groups: ruleset
            .groups
            .into_iter()
            .map(|group| McpTapRuleGroup {
                id: group.id,
                name: group.name,
                enabled: group.enabled,
                source: group.source,
            })
            .collect(),
        values: ruleset.values,
        breakpoints: ruleset
            .breakpoints
            .into_iter()
            .map(|bp| McpTapBreakpointRule {
                id: bp.id,
                pattern: bp.pattern,
                stage: bp.stage,
                enabled: bp.enabled,
            })
            .collect(),
    }
}

fn compute_tap_capture_config_fingerprint(backend: &Backend) -> Result<String, AppError> {
    sha256_json("tap_capture_config:v1", &backend.settings.get().tap)
}

fn build_mcp_tap_config_output(backend: &mut Backend) -> McpTapConfigOutput {
    let status = backend.tap_status();
    let run_mode = backend
        .engine
        .as_mut()
        .and_then(|engine| engine.runtime.mode().ok())
        .map(|mode| match mode {
            crate::domain::RunMode::Rule => "rule",
            crate::domain::RunMode::Global => "global",
            crate::domain::RunMode::Direct => "direct",
        })
        .unwrap_or("unknown")
        .to_owned();
    let config = status
        .temporary_config
        .map_or(status.config, |config| *config);
    let loop_guard = crate::config::tap_loop_guard_clause(config.upstream_mode);
    McpTapConfigOutput {
        running: status.running,
        paused: status.paused,
        binary_available: status.binary_available,
        proxy_addr: status.proxy_addr,
        return_port: status.return_port,
        ca_trusted: status.ca_trusted,
        scope_mode: format_tap_scope_mode(config.scope_mode).to_owned(),
        upstream_mode: format_tap_upstream_mode(config.upstream_mode).to_owned(),
        domains: config.domains,
        processes: config.processes,
        bypass_hosts: config.bypass_hosts,
        block_quic: config.block_quic,
        storage_mb: config.storage_mb,
        loop_guard,
        run_mode,
    }
}

fn apply_incremental_list(
    current: &[String],
    add: Option<&[String]>,
    remove: Option<&[String]>,
    case_insensitive: bool,
) -> (Vec<String>, Vec<String>) {
    let matches_entry = |left: &str, right: &str| {
        if case_insensitive {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    };
    let mut next: Vec<String> = current.to_vec();
    if let Some(removals) = remove {
        let trimmed: Vec<&str> = removals
            .iter()
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
            .collect();
        next.retain(|existing| !trimmed.iter().any(|rem| matches_entry(existing, rem)));
    }
    let mut newly_added = Vec::new();
    if let Some(additions) = add {
        for raw in additions {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !next.iter().any(|existing| matches_entry(existing, trimmed)) {
                let owned = trimmed.to_owned();
                next.push(owned.clone());
                if !current
                    .iter()
                    .any(|existing| matches_entry(existing, trimmed))
                {
                    newly_added.push(owned);
                }
            }
        }
    }
    (next, newly_added)
}

pub(crate) fn find_tap_overridden_rules(
    added_domains: &[String],
    added_processes: &[String],
    existing_rules: &[crate::domain::RuleEntry],
) -> Vec<McpTapOverriddenRule> {
    let is_mitm_rule = |entry: &crate::domain::RuleEntry| {
        entry.proxy == crate::tap::TAP_PROXY_NAME
            || entry.payload.contains(crate::tap::TAP_RETURN_LISTENER_NAME)
            || entry.payload.contains(crate::tap::TAP_PROXY_NAME)
            || entry
                .payload
                .contains(crate::tap::sidecar::TAPD_BINARY_NAME)
    };
    let mut overrides = Vec::new();
    for domain in added_domains {
        let trimmed = domain.trim();
        let is_wildcard = trimmed.starts_with("*.") || trimmed.starts_with('.');
        let target_host = trimmed
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if target_host.is_empty() {
            continue;
        }
        for entry in existing_rules {
            if is_mitm_rule(entry) {
                continue;
            }
            let kind = entry.kind.trim().to_ascii_uppercase();
            let payload = entry.payload.trim();
            let payload_lower = payload.to_ascii_lowercase();
            let matched = match kind.as_str() {
                "DOMAIN" => {
                    payload_lower == target_host
                        || (is_wildcard && payload_lower.ends_with(&format!(".{target_host}")))
                }
                "DOMAIN-SUFFIX" => {
                    target_host == payload_lower
                        || target_host.ends_with(&format!(".{payload_lower}"))
                        || (is_wildcard && payload_lower.ends_with(&format!(".{target_host}")))
                }
                "DOMAIN-KEYWORD" => {
                    !payload_lower.is_empty() && target_host.contains(&payload_lower)
                }
                "DOMAIN-WILDCARD" => {
                    let suffix = payload_lower
                        .trim_start_matches("*.")
                        .trim_start_matches('.');
                    !suffix.is_empty()
                        && (target_host == suffix || target_host.ends_with(&format!(".{suffix}")))
                }
                _ => false,
            };
            if matched {
                overrides.push(McpTapOverriddenRule {
                    target: trimmed.to_owned(),
                    rule: format!("{kind},{payload},{}", entry.proxy),
                    rule_kind: kind,
                    rule_payload: payload.to_owned(),
                    rule_proxy: entry.proxy.clone(),
                });
                break;
            }
        }
    }
    for process in added_processes {
        let trimmed = process.trim();
        if trimmed.is_empty() {
            continue;
        }
        for entry in existing_rules {
            if is_mitm_rule(entry) {
                continue;
            }
            let kind = entry.kind.trim().to_ascii_uppercase();
            if kind == "PROCESS-NAME" && entry.payload.trim().eq_ignore_ascii_case(trimmed) {
                let payload = entry.payload.trim();
                overrides.push(McpTapOverriddenRule {
                    target: trimmed.to_owned(),
                    rule: format!("{kind},{payload},{}", entry.proxy),
                    rule_kind: kind,
                    rule_payload: payload.to_owned(),
                    rule_proxy: entry.proxy.clone(),
                });
                break;
            }
        }
    }
    overrides
}

fn handle_tap_update_scope(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpTapUpdateScopeInput,
) -> Result<McpTapUpdateScopeOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let any_field = input.add_domains.is_some()
        || input.remove_domains.is_some()
        || input.add_processes.is_some()
        || input.remove_processes.is_some()
        || input.add_bypass_hosts.is_some()
        || input.remove_bypass_hosts.is_some()
        || input.scope_mode.is_some()
        || input.upstream_mode.is_some()
        || input.block_quic.is_some()
        || input.storage_mb.is_some();
    if !any_field {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one MitM scope setting to update",
        ));
    }

    let previous_config = backend.settings.get().tap.normalized();
    let mut next_config = previous_config.clone();
    let (next_domains, newly_added_domains) = apply_incremental_list(
        &previous_config.domains,
        input.add_domains.as_deref(),
        input.remove_domains.as_deref(),
        true,
    );
    let (next_processes, newly_added_processes) = apply_incremental_list(
        &previous_config.processes,
        input.add_processes.as_deref(),
        input.remove_processes.as_deref(),
        false,
    );
    let (next_bypass_hosts, _) = apply_incremental_list(
        &previous_config.bypass_hosts,
        input.add_bypass_hosts.as_deref(),
        input.remove_bypass_hosts.as_deref(),
        true,
    );
    next_config.domains = next_domains;
    next_config.processes = next_processes;
    next_config.bypass_hosts = next_bypass_hosts;

    if let Some(ref mode) = input.scope_mode {
        next_config.scope_mode = parse_tap_scope_mode(mode)?;
    }
    if let Some(ref upstream) = input.upstream_mode {
        next_config.upstream_mode = parse_tap_upstream_mode(upstream)?;
    }
    if let Some(block_quic) = input.block_quic {
        next_config.block_quic = block_quic;
    }
    if let Some(storage_mb) = input.storage_mb {
        next_config.storage_mb = storage_mb;
    }

    next_config = next_config.normalized();
    next_config.validate()?;

    let mut changes_summary = Vec::new();
    if next_config.scope_mode != previous_config.scope_mode {
        changes_summary.push(format!(
            "scope_mode: {} -> {}",
            format_tap_scope_mode(previous_config.scope_mode),
            format_tap_scope_mode(next_config.scope_mode)
        ));
    }
    if next_config.upstream_mode != previous_config.upstream_mode {
        changes_summary.push(format!(
            "upstream_mode: {} -> {}",
            format_tap_upstream_mode(previous_config.upstream_mode),
            format_tap_upstream_mode(next_config.upstream_mode)
        ));
    }
    if next_config.domains != previous_config.domains {
        changes_summary.push(format!(
            "domains: {} -> {} target(s)",
            previous_config.domains.len(),
            next_config.domains.len()
        ));
    }
    if next_config.processes != previous_config.processes {
        changes_summary.push(format!(
            "processes: {} -> {} target(s)",
            previous_config.processes.len(),
            next_config.processes.len()
        ));
    }
    if next_config.bypass_hosts != previous_config.bypass_hosts {
        changes_summary.push(format!(
            "bypass_hosts: {} -> {} host(s)",
            previous_config.bypass_hosts.len(),
            next_config.bypass_hosts.len()
        ));
    }
    if next_config.block_quic != previous_config.block_quic {
        changes_summary.push(format!(
            "block_quic: {} -> {}",
            previous_config.block_quic, next_config.block_quic
        ));
    }
    if next_config.storage_mb != previous_config.storage_mb {
        changes_summary.push(format!(
            "storage_mb: {} -> {} MB",
            previous_config.storage_mb, next_config.storage_mb
        ));
    }

    let switching_to_all_http = next_config.scope_mode == crate::tap::TapScopeMode::AllHttp
        && previous_config.scope_mode != crate::tap::TapScopeMode::AllHttp;
    let confirmed = input.confirmed.unwrap_or(false);
    if switching_to_all_http && !confirmed {
        let current_config = build_mcp_tap_config_output(backend);
        return Ok(McpTapUpdateScopeOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning: Some(
                "切换为 all_http 将对所有 443/8443 TLS 流量进行 MitM 抓包解密（未配置 bypass_hosts 的敏感站点也会被解密）。请向用户确认后传入 confirmed: true 重新调用。"
                    .into(),
            ),
            changes_summary,
            reloaded: false,
            overridden_rules: Vec::new(),
            config: current_config,
            snapshot_id: None,
            summary: "Switching MitM capture scope to all_http requires user confirmation".into(),
        });
    }

    if changes_summary.is_empty() {
        let current_config = build_mcp_tap_config_output(backend);
        return Ok(McpTapUpdateScopeOutput {
            applied: true,
            needs_confirmation: false,
            risk: "low".into(),
            impact_warning: None,
            changes_summary,
            reloaded: false,
            overridden_rules: Vec::new(),
            config: current_config,
            snapshot_id: None,
            summary: "No MitM capture scope settings changed".into(),
        });
    }

    backend.mcp.shared_state().revalidate_write(auth)?;
    let was_running = backend.tap.is_running();
    backend.update_tap_config(next_config)?;
    let after_fingerprint = compute_tap_capture_config_fingerprint(backend)?;
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "tap_capture_config",
        "tap_scope",
        format!(
            "Updated MitM capture scope ({})",
            changes_summary.join(", ")
        ),
        after_fingerprint,
        McpUndoPayload::TapCaptureConfig { previous_config },
    );
    tray_state.invalidate();
    let live_rules = backend
        .engine
        .as_mut()
        .and_then(|engine| engine.runtime.rules().ok())
        .unwrap_or_default();
    let overridden_rules =
        find_tap_overridden_rules(&newly_added_domains, &newly_added_processes, &live_rules);
    let updated_config = build_mcp_tap_config_output(backend);
    let risk = if switching_to_all_http { "high" } else { "low" };
    Ok(McpTapUpdateScopeOutput {
        applied: true,
        needs_confirmation: false,
        risk: risk.into(),
        impact_warning: switching_to_all_http.then(|| {
            "已切换为 all_http 全量抓包模式；如需撤回可调用 verge_revert_last_change。".into()
        }),
        summary: format!(
            "Updated MitM capture scope (reloaded={}, changes={})",
            was_running,
            changes_summary.len()
        ),
        changes_summary,
        reloaded: was_running,
        overridden_rules,
        config: updated_config,
        snapshot_id,
    })
}

fn handle_tap_control_task(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    args: TapControlArgs,
    reply: oneshot::Sender<Result<McpTapControlOutput, AppError>>,
) {
    if let Err(err) = backend.mcp.shared_state().revalidate_write(auth) {
        let _ = reply.send(Err(err));
        return;
    }
    backend.reap_tap_if_exited();
    if let Err(e) = args.validate() {
        let _ = reply.send(Err(e));
        return;
    }
    let action = args.action.clone();
    let confirmed = args.confirmed.unwrap_or(false);
    if action != "start"
        && (backend.tap.diagnosis_status().is_some() || args.instance_id.is_some())
        && let Err(e) = backend
            .tap
            .authorize_instance(auth, args.instance_id.as_deref())
    {
        let _ = reply.send(Err(e));
        return;
    }
    match action.as_str() {
        "renew" => {
            let result = backend.tap.renew_diagnosis(auth, args.ttl_secs).map(|()| {
                let current = backend.tap_status();
                McpTapControlOutput {
                    applied: true,
                    needs_confirmation: false,
                    risk: "low".into(),
                    action,
                    impact_warning: None,
                    running: current.running,
                    paused: current.paused,
                    proxy_addr: current.proxy_addr,
                    return_port: current.return_port,
                    summary: "Extended temporary MitM capture".into(),
                    instance_id: current.instance_id,
                    diagnosis: current.diagnosis,
                }
            });
            let _ = reply.send(result);
        }
        "start" | "stop" => {
            let current = backend.tap_status();
            if !confirmed {
                let warning = if action == "start" {
                    "启动 MitM 抓包会拉起 verge-tapd 并重载 Mihomo 内核以置顶注入抓包规则，活跃连接可能短暂中断。请向用户确认后传入 confirmed: true 重新调用。"
                } else {
                    "停止 MitM 抓包会关闭 verge-tapd 并重载 Mihomo 内核以移除抓包转发规则，活跃连接可能短暂中断。请向用户确认后传入 confirmed: true 重新调用。"
                };
                let _ = reply.send(Ok(McpTapControlOutput {
                    instance_id: current.instance_id,
                    diagnosis: current.diagnosis,
                    applied: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    action: action.clone(),
                    impact_warning: Some(warning.into()),
                    running: current.running,
                    paused: current.paused,
                    proxy_addr: current.proxy_addr,
                    return_port: current.return_port,
                    summary: format!("Confirmation required before MitM '{action}'"),
                }));
                return;
            }
            let outcome = if args.temporary() {
                backend.start_diagnosis(auth, &args)
            } else if action == "start" {
                let config = backend.settings.get().tap.clone();
                backend.start_tap(config)
            } else {
                backend.stop_tap()
            };
            match outcome {
                Ok(status) => {
                    tray_state.invalidate();
                    let summary = if action == "start" {
                        "Started MitM capture session".into()
                    } else {
                        "Stopped MitM capture session".into()
                    };
                    let _ = reply.send(Ok(McpTapControlOutput {
                        instance_id: status.instance_id,
                        diagnosis: status.diagnosis,
                        applied: true,
                        needs_confirmation: false,
                        risk: "high".into(),
                        action,
                        impact_warning: None,
                        running: status.running,
                        paused: status.paused,
                        proxy_addr: status.proxy_addr,
                        return_port: status.return_port,
                        summary,
                    }));
                }
                Err(err) => {
                    let _ = reply.send(Err(err));
                }
            }
        }
        "pause" | "resume" => {
            let result = backend
                .set_tap_paused(action == "pause")
                .map(|status| {
                    tray_state.invalidate();
                    McpTapControlOutput {
                        instance_id: status.instance_id,
                        diagnosis: status.diagnosis,
                        applied: true,
                        needs_confirmation: false,
                        risk: "low".into(),
                        action,
                        impact_warning: None,
                        running: status.running,
                        paused: status.paused,
                        proxy_addr: status.proxy_addr,
                        return_port: status.return_port,
                        summary: if status.paused {
                            "Paused MitM capture".into()
                        } else {
                            "Resumed MitM capture".into()
                        },
                    }
                })
                .map_err(sanitize_tap_mcp_error);
            let _ = reply.send(result);
        }
        "clear_flows" => {
            let Some((api_addr, ui_token)) = backend.tap.api_credentials() else {
                let _ = reply.send(Err(tap_not_running_error()));
                return;
            };
            let current = backend.tap_status();
            let state = backend.mcp.shared_state();
            let auth = auth.clone();
            thread::spawn(move || {
                let result = (|| {
                    state.revalidate_write(&auth)?;
                    let client = crate::tap::client::TapClient::new(api_addr, ui_token)?;
                    client.clear_flows()?;
                    Ok(McpTapControlOutput {
                        instance_id: current.instance_id,
                        diagnosis: current.diagnosis,
                        applied: true,
                        needs_confirmation: false,
                        risk: "low".into(),
                        action,
                        impact_warning: None,
                        running: true,
                        paused: current.paused,
                        proxy_addr: current.proxy_addr,
                        return_port: current.return_port,
                        summary: "Cleared captured MitM flows".into(),
                    })
                })()
                .map_err(sanitize_tap_mcp_error);
                let _ = reply.send(result);
            });
        }
        other => {
            let _ = reply.send(Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "unsupported action '{other}'; expected start, stop, pause, resume, or clear_flows"
                ),
            )));
        }
    }
}

pub(super) fn handle_commit(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    commit: DaemonMcpCommit,
) {
    match commit {
        DaemonMcpCommit::SelectFastest {
            auth,
            group,
            selected_proxy,
            delay_ms,
            retested,
            candidates_considered,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let res = execute_runtime_write_via_pipeline(
                    backend,
                    RuntimeCommand::SelectProxy {
                        group: group.clone(),
                        proxy: selected_proxy.clone(),
                    },
                )?;
                tray_state.invalidate();
                let mut proxies_resp =
                    backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
                backend.order_proxy_groups(&mut proxies_resp);
                tray::send_response(server, proxies_resp);
                Ok(McpSelectFastestProxyOutput {
                    group,
                    selected_proxy,
                    delay_ms,
                    retested,
                    candidates_considered,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpCommit::UpdateProfileYaml {
            auth,
            profile_id,
            profile_name,
            expected_instance_meta,
            result: fetched,
            reply,
        } => {
            backend.update_scheduler.finish(&profile_id);
            let result = (|| {
                let yaml = fetched?;
                backend.mcp.shared_state().revalidate_write(&auth)?;
                if backend.profiles.profile_instance_meta(&profile_id) != expected_instance_meta {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Profile was deleted or replaced while refreshing; retry",
                    ));
                }
                backend
                    .profiles
                    .validate_agent_profile_yaml_update(&profile_id, &yaml)?;
                let changes_runtime =
                    backend.profiles.selected() == Some(&profile_id) && backend.engine.is_some();
                let previous_selections = if changes_runtime {
                    backend.snapshot_select_group_selections()
                } else {
                    std::collections::BTreeMap::new()
                };
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::UpdateProfileYaml {
                        id: profile_id.clone(),
                        yaml,
                    },
                )?;
                if changes_runtime {
                    backend
                        .apply_subscription_refresh_reselections(&profile_id, &previous_selections);
                }
                tray_state.invalidate();
                let updated_at = backend
                    .profiles
                    .list()
                    .iter()
                    .find(|p| p.id == profile_id)
                    .map(|p| p.updated_at)
                    .unwrap_or_else(|| {
                        SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                    });
                Ok(McpUpdateProfileOutput {
                    profile_id: profile_id.as_str().to_owned(),
                    profile_name,
                    updated_at,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpCommit::ApplyGeoData {
            auth,
            kind,
            kind_label,
            asset,
            result,
            reply,
        } => {
            backend.geo_job_running = false;
            let outcome = match result {
                Ok((candidate, digest)) => {
                    let applied = (|| {
                        backend.mcp.shared_state().revalidate_write(&auth)?;
                        backend.optimization.invalidate();
                        if backend.engine.is_none() {
                            return Err(backend.runtime_unavailable());
                        }
                        backend.apply_geo_candidate(kind, &asset, &candidate, &digest)?;
                        tray_state.invalidate();
                        Ok(McpUpdateGeoDataOutput {
                            updated: true,
                            needs_confirmation: false,
                            risk: "high".into(),
                            kind: kind_label.into(),
                            impact_warning: None,
                            changes_summary: vec![format!(
                                "已更新 GeoData ({kind_label}: {asset}) 并重载 Mihomo 内核"
                            )],
                            summary: format!(
                                "Updated GeoData ({kind_label}) and reloaded Mihomo core"
                            ),
                        })
                    })();
                    let _ = std::fs::remove_file(&candidate);
                    applied
                }
                Err(err) => Err(err),
            };
            let _ = reply.send(outcome);
        }
        DaemonMcpCommit::FinishSystemProxy {
            auth,
            settings,
            session,
            refreshed_services,
            previous_settings,
            previous_enabled,
            is_high_impact,
            changes_summary,
            result,
            reply,
        } => {
            backend.settings = settings;
            backend.proxy_session = session;
            backend.proxy_job_running = false;
            if let Some(services) = refreshed_services
                && !backend.explicit_services
                && !services.is_empty()
            {
                backend.config.services = services.clone();
                backend.system_proxy.set_managed_services(services);
            }
            backend.refresh_pac_script();
            tray_state.invalidate();
            let outcome = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let state_summary = result?;
                let settings_snapshot = (*backend.settings.get().system_proxy).clone();
                let verge_enabled = verge_system_proxy_enabled(backend);
                let after_fingerprint = compute_system_proxy_fingerprint_from_parts(
                    &settings_snapshot,
                    verge_enabled,
                    &state_summary,
                )?;
                let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                    "system_proxy",
                    "system_proxy",
                    format!("Updated system proxy ({})", changes_summary.join(", ")),
                    after_fingerprint,
                    McpUndoPayload::SystemProxy {
                        previous_settings,
                        previous_enabled,
                    },
                );
                let current = McpSystemProxyOutput {
                    settings: summarize_system_proxy_settings(
                        &settings_snapshot,
                        backend.redact_log_text(&settings_snapshot.pac_script),
                    ),
                    state: state_summary,
                };
                Ok(McpUpdateSystemProxyOutput {
                    applied: true,
                    needs_confirmation: false,
                    risk: if is_high_impact { "high" } else { "low" }.into(),
                    impact_warning: is_high_impact.then(|| {
                        "已应用高风险系统代理变更；如出现连通性问题可调用 verge_revert_last_change 还原。"
                            .into()
                    }),
                    summary: format!("Updated system proxy: {}", changes_summary.join(", ")),
                    changes_summary,
                    current,
                    snapshot_id,
                })
            })();
            let _ = reply.send(outcome);
        }
        DaemonMcpCommit::FinishRevertSystemProxy {
            auth,
            snapshot_id,
            change_kind,
            target,
            settings,
            session,
            refreshed_services,
            result,
            reply,
        } => {
            backend.settings = settings;
            backend.proxy_session = session;
            backend.proxy_job_running = false;
            if let Some(services) = refreshed_services
                && !backend.explicit_services
                && !services.is_empty()
            {
                backend.config.services = services.clone();
                backend.system_proxy.set_managed_services(services);
            }
            backend.refresh_pac_script();
            tray_state.invalidate();
            let outcome = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                result?;
                let remaining_snapshots = backend
                    .mcp
                    .shared_state()
                    .remove_undo_snapshot(&snapshot_id);
                broadcast_profiles_list(backend, server);
                Ok(McpRevertChangeOutput {
                    reverted: true,
                    snapshot_id,
                    change_kind,
                    target,
                    remaining_snapshots,
                    summary: "Reverted system proxy settings to previous snapshot".into(),
                })
            })();
            let _ = reply.send(outcome);
        }
        DaemonMcpCommit::RecordNodeProbeMetrics {
            auth,
            timeout_secs,
            provider,
            items,
            reply,
        } => {
            let realtime_items: Vec<crate::domain::NodeProbeCompletedItem> = items
                .iter()
                .map(|item| crate::domain::NodeProbeCompletedItem {
                    node_ref: item.node_ref.clone(),
                    node_id: item.node_id.clone(),
                    dialers: item.dialers.clone(),
                    ipv4: item.probe.ipv4.clone(),
                    ipv6: item.probe.ipv6.clone(),
                    ipv4_error: item.probe.ipv4_error.clone(),
                    ipv6_error: item.probe.ipv6_error.clone(),
                    probed_at: item.probed_at,
                    provider_id: item.probe.provider_id.clone(),
                    revision: item.revision.clone(),
                })
                .collect();
            let outcome = commit_node_probe_metrics(backend, &auth, timeout_secs, provider, items);
            if outcome.is_ok() {
                let revision = backend.profiles.nodes().revision();
                server.broadcast_gui_realtime(crate::domain::RealtimeEvent::NodeProbeCompleted {
                    revision,
                    items: realtime_items,
                });
            }
            let _ = reply.send(outcome);
        }
        DaemonMcpCommit::RecordNodeDelayMetrics {
            auth,
            url,
            timeout_ms,
            items,
            metrics,
            reply,
        } => {
            let outcome = commit_node_delay_metrics(backend, &auth, url, timeout_ms, items, metrics);
            let _ = reply.send(outcome);
        }
        DaemonMcpCommit::RecordNodeRouteComparisonMetrics {
            auth,
            node_id,
            manual_node_ids,
            provider,
            routes,
            reply,
        } => {
            let outcome = commit_node_route_comparison_metrics(
                backend,
                &auth,
                node_id,
                &manual_node_ids,
                provider,
                routes,
                server,
            );
            let _ = reply.send(outcome);
        }
    }
}

fn execute_profile_write_via_pipeline(
    backend: &mut Backend,
    command: AppCommand,
) -> Result<crate::domain::AppCommandResult, AppError> {
    match backend.execute_with_context(
        UiRequest::Profile(command),
        mcp_command_context(CommandRisk::LowRiskWrite),
    ) {
        crate::ui::UiResponse::Profile { result, .. } => result,
        _ => Err(AppError::new(
            ErrorCode::PlatformFailed,
            "unexpected response for MCP profile write",
        )),
    }
}

fn execute_runtime_write_via_pipeline(
    backend: &mut Backend,
    command: RuntimeCommand,
) -> Result<crate::domain::RuntimeCommandResult, AppError> {
    match backend.execute_with_context(
        UiRequest::Runtime(command),
        mcp_command_context(CommandRisk::LowRiskWrite),
    ) {
        crate::ui::UiResponse::Runtime { result, .. } => result,
        _ => Err(AppError::new(
            ErrorCode::PlatformFailed,
            "unexpected response for MCP runtime write",
        )),
    }
}

fn mcp_command_context(max_risk: CommandRisk) -> CommandContext {
    CommandContext {
        actor: CommandActor::Agent,
        approval: Some(CommandApproval { max_risk }),
    }
}

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn sensitive_refs(values: &[String]) -> Vec<&str> {
    values
        .iter()
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .collect()
}

fn text_redactor<'a>(backend: &'a Backend, sensitive: &'a [&str]) -> impl Fn(&str) -> String + 'a {
    move |text| {
        crate::application::redact_sensitive_text(text, &backend.config.secret, sensitive)
            .into_owned()
    }
}

// Keep the section and truncation contract of config::redact_yaml_str for already parsed profiles.
fn redact_profile_yaml(
    parsed: &serde_yaml::Value,
    secret: &str,
    sensitive: &[&str],
    section: Option<&str>,
    max_chars: usize,
) -> Result<(String, bool, usize, Vec<String>), AppError> {
    let map = parsed.as_mapping().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        )
    })?;
    let mut keys: Vec<_> = map
        .keys()
        .filter_map(|key| key.as_str().map(str::to_owned))
        .collect();
    keys.sort();
    let section = section.map(str::trim).filter(|key| !key.is_empty());
    let redacted = if let Some(key) = section {
        let value = map.get(key).ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("top-level YAML section '{key}' not found"),
            )
        })?;
        // Retain the parent key so credential and DNS redaction use the same context.
        let mut wrapper = serde_yaml::Mapping::new();
        wrapper.insert(serde_yaml::Value::String(key.to_owned()), value.clone());
        crate::config::redact_yaml_value(&serde_yaml::Value::Mapping(wrapper))
    } else {
        crate::config::redact_yaml_value(parsed)
    };
    let rendered = serde_yaml::to_string(&redacted)
        .map_err(|err| AppError::new(ErrorCode::StorageFailed, err.to_string()))?;
    let scrubbed = crate::application::redact_sensitive_text(&rendered, secret, sensitive);
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        let yaml = match scrubbed {
            std::borrow::Cow::Borrowed(_) => rendered,
            std::borrow::Cow::Owned(yaml) => yaml,
        };
        return Ok((yaml, false, total_chars, keys));
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    let hint = if section.is_some() {
        "increase `max_chars` (up to 262144) to inspect more of this section"
    } else {
        "pass `section` to inspect a specific top-level key or increase `max_chars` (up to 262144)"
    };
    Ok((
        format!("{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars; {hint})"),
        true,
        total_chars,
        keys,
    ))
}

#[test]
fn parsed_profile_yaml_matches_string_redaction_and_truncation() {
    let raw = "rules: [直连, proxy]\npassword: sample-password\nnote: 控制示例 sample-secret extra-value\ndns:\n  nameserver: [\"https://dns.example.org/path?key=example\"]\n";
    let parsed = crate::config::parse_yaml_mapping(raw).unwrap();
    let sensitive = ["extra-value"];
    for section in [
        None,
        Some(" "),
        Some(" rules "),
        Some("password"),
        Some("dns"),
        Some("note"),
        Some("missing"),
    ] {
        for limit in [9, 1024] {
            assert_eq!(
                redact_profile_yaml(&parsed, "sample-secret", &sensitive, section, limit),
                crate::config::redact_yaml_str(raw, "sample-secret", &sensitive, section, limit),
                "section={section:?}, limit={limit}"
            );
        }
    }
}

fn clamp_yaml_max_chars(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_PROFILE_YAML_MAX_CHARS)
        .clamp(MIN_PROFILE_YAML_MAX_CHARS, MAX_PROFILE_YAML_MAX_CHARS)
}

fn summarize_update_policy(policy: &UpdatePolicy) -> (bool, Option<u64>) {
    match policy {
        UpdatePolicy::Manual => (false, None),
        UpdatePolicy::Interval { seconds } => (true, Some((*seconds).div_ceil(60).max(1))),
    }
}

fn broadcast_profiles_list(backend: &mut Backend, server: &Arc<crate::ipc::IpcServer>) {
    if let Ok(list) = backend.execute_profile_with_context(
        AppCommand::ListProfiles,
        mcp_command_context(CommandRisk::ReadOnly),
    ) {
        tray::send_response(
            server,
            crate::ui::UiResponse::Profile {
                request: AppCommand::ListProfiles,
                result: Ok(list),
            },
        );
    }
}

fn resolve_profile_target(
    backend: &Backend,
    profile_id: Option<&str>,
    name: Option<&str>,
    fallback_to_active: bool,
) -> Result<Profile, AppError> {
    if let Some(raw_id) = profile_id.map(str::trim).filter(|s| !s.is_empty()) {
        let id = ProfileId::parse(raw_id)?;
        return backend
            .profiles
            .list()
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| {
                AppError::new(ErrorCode::NotFound, format!("Profile '{raw_id}' not found"))
            });
    }
    if let Some(raw_name) = name.map(str::trim).filter(|s| !s.is_empty()) {
        let exact: Vec<&Profile> = backend
            .profiles
            .list()
            .iter()
            .filter(|p| p.name == raw_name)
            .collect();
        if exact.len() == 1 {
            return Ok(exact[0].clone());
        }
        if exact.len() > 1 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("Multiple profiles share name '{raw_name}'; specify profile_id instead"),
            ));
        }
        let ci: Vec<&Profile> = backend
            .profiles
            .list()
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(raw_name))
            .collect();
        if ci.len() == 1 {
            return Ok(ci[0].clone());
        }
        if ci.len() > 1 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("Multiple profiles match name '{raw_name}'; specify profile_id instead"),
            ));
        }
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("Profile named '{raw_name}' not found"),
        ));
    }
    if fallback_to_active {
        let selected = backend.profiles.selected().ok_or_else(|| {
            AppError::new(
                ErrorCode::Conflict,
                "no active profile selected; specify profile_id or name",
            )
        })?;
        return backend
            .profiles
            .list()
            .iter()
            .find(|p| &p.id == selected)
            .cloned()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Active profile not found"));
    }
    Err(AppError::new(ErrorCode::InvalidInput, "specify profile_id"))
}

fn resolve_global_script_preview_profile(
    backend: &Backend,
    profile_id: Option<&str>,
) -> Result<Profile, AppError> {
    if let Some(id) = profile_id.map(str::trim).filter(|s| !s.is_empty()) {
        return resolve_profile_target(backend, Some(id), None, false);
    }
    if let Some(selected) = backend.profiles.selected()
        && let Some(profile) = backend.profiles.list().iter().find(|p| &p.id == selected)
    {
        return Ok(profile.clone());
    }
    backend.profiles.list().first().cloned().ok_or_else(|| {
        AppError::new(
            ErrorCode::Conflict,
            "Import or create at least one profile before previewing a global script",
        )
    })
}

fn handle_set_script(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    profile_id: Option<&str>,
    script: String,
    enabled: bool,
) -> Result<McpSetScriptOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    if enabled && script.trim().is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "script must not be empty when enabled is true",
        ));
    }
    let profile = profile_id
        .map(|id| resolve_profile_target(backend, Some(id), None, false))
        .transpose()?;
    let scope = profile.as_ref().map(|profile| &profile.id);
    if scope.is_none() && enabled && backend.profiles.list().is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Import a profile before enabling a script",
        ));
    }

    let previous = backend.profiles.load_script_state(scope)?;
    let previous_enabled = backend.profiles.script_enabled(scope)?;
    let previous_enabled_override = backend.profiles.script_enabled_override(scope);
    let validated = backend
        .profiles
        .validate_agent_script_write(scope, &script, enabled)?;
    for (_, _, after) in &validated {
        backend.validate_compiled_offline(after)?;
    }
    // Global writes validate every profile, but show only the selected profile's diff.
    let preview = if scope.is_some() {
        Some(
            validated
                .first()
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?,
        )
    } else {
        resolve_global_script_preview_profile(backend, None)
            .ok()
            .and_then(|target| {
                validated
                    .iter()
                    .find(|(id, _, _)| id == &target.id)
                    .or_else(|| validated.first())
            })
    };
    let diff = preview.map(|(_, before, after)| {
        let sensitive = backend.sensitive_values();
        compute_script_diff_summary(
            &crate::config::redact_yaml_value(before),
            &crate::config::redact_yaml_value(after),
            &backend.config.secret,
            &sensitive_refs(&sensitive),
        )
    });
    drop(validated);

    backend.mcp.shared_state().revalidate_write(auth)?;
    let next_script = crate::script::ProfileScript {
        draft: if script.trim().is_empty() {
            previous.editor_source().unwrap_or_default().to_owned()
        } else {
            script.clone()
        },
        active: enabled.then_some(script),
        ..Default::default()
    };
    backend.apply_profile_script_atomically(scope, next_script)?;
    let reloaded = backend.engine.is_some()
        && backend
            .profiles
            .selected()
            .is_some_and(|selected| scope.is_none_or(|id| selected == id));
    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    let after_fingerprint = compute_profile_script_fingerprint(backend, scope)?.unwrap_or_default();
    let action = if enabled { "Enabled" } else { "Disabled" };
    let saved = if enabled {
        "Saved and enabled"
    } else {
        "Disabled"
    };
    let (kind, target_name, undo_summary, summary) = match &profile {
        Some(profile) => (
            "profile_script",
            profile.name.as_str(),
            format!("{action} script for profile '{}'", profile.name),
            format!("{saved} script for profile '{}'", profile.name),
        ),
        None => (
            "global_script",
            "global",
            format!("{action} global profile script"),
            format!("{saved} global script"),
        ),
    };
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        kind,
        scope.map_or("global", ProfileId::as_str),
        undo_summary,
        after_fingerprint,
        McpUndoPayload::ProfileScript {
            scope: scope.cloned(),
            target_name: target_name.to_owned(),
            previous_published: previous.published,
            previous_draft: previous.draft,
            previous_enabled,
            previous_enabled_override,
        },
    );
    let after_state = backend.profiles.script(scope)?;
    Ok(McpSetScriptOutput {
        scope: if scope.is_some() { "profile" } else { "global" }.into(),
        profile_id: scope.map(|id| id.as_str().to_owned()),
        profile_name: profile.map(|profile| profile.name),
        enabled,
        has_draft: after_state.has_draft,
        revision: after_state.revision,
        reloaded,
        snapshot_id,
        diff,
        summary,
    })
}

fn handle_set_script_enabled(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    scope_name: &str,
    profile_id: Option<&str>,
    enabled: bool,
) -> Result<McpSetScriptOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let (scope_label, profile) = resolve_pipeline_scope(backend, scope_name, profile_id)?;
    let scope = profile.as_ref().map(|p| &p.id);
    if scope.is_none() && enabled && backend.profiles.list().is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Import a profile before enabling a script",
        ));
    }
    let previous = backend.profiles.load_script_state(scope)?;
    let previous_enabled = backend.profiles.script_enabled(scope)?;
    let previous_enabled_override = backend.profiles.script_enabled_override(scope);
    let candidate_source = if enabled {
        let Some(published) = previous
            .published
            .as_deref()
            .filter(|src| !src.trim().is_empty())
        else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "No published script exists to enable; publish a draft first via verge_publish_script_draft",
            ));
        };
        published
    } else {
        ""
    };
    let redact_err = |err: AppError| AppError::new(err.code, backend.redact_log_text(&err.message));
    let validated = backend
        .profiles
        .validate_agent_script_write(scope, candidate_source, enabled)
        .map_err(redact_err)?;
    for (_, _, after) in &validated {
        backend.validate_compiled_offline(after).map_err(redact_err)?;
    }
    let preview = if scope.is_some() {
        validated.first()
    } else {
        resolve_global_script_preview_profile(backend, None)
            .ok()
            .and_then(|target| {
                validated
                    .iter()
                    .find(|(id, _, _)| id == &target.id)
                    .or_else(|| validated.first())
            })
    };
    let diff = preview.map(|(_, before, after)| {
        let sensitive = backend.sensitive_values();
        compute_script_diff_summary(
            &crate::config::redact_yaml_value(before),
            &crate::config::redact_yaml_value(after),
            &backend.config.secret,
            &sensitive_refs(&sensitive),
        )
    });
    drop(validated);

    backend.mcp.shared_state().revalidate_write(auth)?;
    let now = current_unix_timestamp();
    backend.execute_script_command(
        AppCommand::SetScriptEnabled {
            id: scope.cloned(),
            enabled,
        },
        now,
    )?;
    let reloaded = backend.engine.is_some()
        && backend
            .profiles
            .selected()
            .is_some_and(|selected| scope.is_none_or(|id| selected == id));
    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    let after_fingerprint = compute_profile_script_fingerprint(backend, scope)?.unwrap_or_default();
    let after_state = backend.profiles.script(scope)?;
    let action = if enabled { "Enabled" } else { "Disabled" };
    let (kind, target_name, summary) = match &profile {
        Some(p) => (
            "profile_script",
            p.name.as_str(),
            format!("{action} published script for profile '{}'", p.name),
        ),
        None => (
            "global_script",
            "global",
            format!("{action} published global script"),
        ),
    };
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        kind,
        scope.map_or("global", ProfileId::as_str),
        summary.clone(),
        after_fingerprint,
        McpUndoPayload::ProfileScript {
            scope: scope.cloned(),
            target_name: target_name.to_owned(),
            previous_published: previous.published,
            previous_draft: previous.draft,
            previous_enabled,
            previous_enabled_override,
        },
    );
    Ok(McpSetScriptOutput {
        scope: scope_label,
        profile_id: scope.map(|id| id.as_str().to_owned()),
        profile_name: profile.map(|p| p.name),
        enabled: after_state.active.is_some(),
        has_draft: after_state.has_draft,
        revision: after_state.revision,
        reloaded,
        snapshot_id,
        diff,
        summary,
    })
}

fn normalize_path_for_match(path: &std::path::Path) -> std::path::PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(canon_parent) = std::fs::canonicalize(parent)
    {
        return canon_parent.join(name);
    }
    let mut normalized = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    normalized
}

fn ensure_draft_not_referenced_by_pipeline_js_file(
    backend: &Backend,
    scope: Option<&ProfileId>,
) -> Result<(), AppError> {
    let paths = backend.profiles.paths();
    let draft_path = match scope {
        Some(id) => paths.profile_script_draft_file(id.as_str()),
        None => paths.global_script_draft_file(),
    };
    let target = normalize_path_for_match(&draft_path);
    let mut pipelines: Vec<(std::path::PathBuf, crate::config::pipeline::PipelineConfig)> = vec![(
        paths.profiles_dir(),
        backend.profiles.global_pipeline_draft().clone(),
    )];
    for profile in backend.profiles.list() {
        pipelines.push((
            paths.profile_dir(profile.id.as_str()),
            backend.profiles.profile_merge_draft(&profile.id),
        ));
    }
    for (root, cfg) in pipelines {
        for step in &cfg.steps {
            let crate::config::pipeline::PipelineOp::Js(js) = &step.op else {
                continue;
            };
            let Some(rel) = js.file.as_deref() else {
                continue;
            };
            if normalize_path_for_match(&root.join(rel)) == target {
                return Err(AppError::new(
                    ErrorCode::PermissionDenied,
                    format!(
                        "Cannot overwrite script draft via MCP while pipeline step '{}' references it via js.file",
                        step.id
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn handle_save_script_draft(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    scope_name: &str,
    profile_id: Option<&str>,
    script: String,
) -> Result<McpSetScriptOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let (scope_label, profile) = resolve_pipeline_scope(backend, scope_name, profile_id)?;
    let scope = profile.as_ref().map(|p| &p.id);
    ensure_draft_not_referenced_by_pipeline_js_file(backend, scope)?;
    let previous = backend.profiles.load_script_state(scope)?;
    let previous_enabled = backend.profiles.script_enabled(scope)?;
    let previous_enabled_override = backend.profiles.script_enabled_override(scope);
    let now = current_unix_timestamp();
    backend.execute_script_command(
        AppCommand::SaveScriptDraft {
            id: scope.cloned(),
            source: script,
        },
        now,
    )?;
    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    let after_fingerprint = compute_profile_script_fingerprint(backend, scope)?.unwrap_or_default();
    let after_state = backend.profiles.script(scope)?;
    let (kind, target_name, summary) = match &profile {
        Some(p) => (
            "profile_script",
            p.name.as_str(),
            format!("Saved unpublished script draft for profile '{}'", p.name),
        ),
        None => (
            "global_script",
            "global",
            "Saved unpublished global script draft".into(),
        ),
    };
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        kind,
        scope.map_or("global", ProfileId::as_str),
        summary.clone(),
        after_fingerprint,
        McpUndoPayload::ProfileScript {
            scope: scope.cloned(),
            target_name: target_name.to_owned(),
            previous_published: previous.published,
            previous_draft: previous.draft,
            previous_enabled,
            previous_enabled_override,
        },
    );
    Ok(McpSetScriptOutput {
        scope: scope_label,
        profile_id: scope.map(|id| id.as_str().to_owned()),
        profile_name: profile.map(|p| p.name),
        enabled: after_state.active.is_some(),
        has_draft: after_state.has_draft,
        revision: after_state.revision,
        reloaded: false,
        snapshot_id,
        diff: None,
        summary,
    })
}

#[allow(clippy::too_many_arguments)]
fn handle_publish_script_draft(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    scope_name: &str,
    profile_id: Option<&str>,
    script: Option<String>,
    expected_revision: String,
) -> Result<McpSetScriptOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let (scope_label, profile) = resolve_pipeline_scope(backend, scope_name, profile_id)?;
    let scope = profile.as_ref().map(|p| &p.id);
    let previous = backend.profiles.load_script_state(scope)?;
    let previous_enabled = backend.profiles.script_enabled(scope)?;
    let previous_enabled_override = backend.profiles.script_enabled_override(scope);
    if previous.revision != expected_revision {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!(
                "script revision mismatch (expected '{expected_revision}', current '{}'); reload script detail before publishing",
                previous.revision
            ),
        ));
    }
    let candidate = match script.as_deref() {
        Some(src) => {
            if src.trim().is_empty() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "script must not be empty when publishing",
                ));
            }
            src
        }
        None => previous
            .draft
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    "No unpublished script draft to publish",
                )
            })?,
    };
    let redact_err = |err: AppError| AppError::new(err.code, backend.redact_log_text(&err.message));
    let validated = backend
        .profiles
        .validate_agent_script_write(scope, candidate, true)
        .map_err(redact_err)?;
    for (_, _, after) in &validated {
        backend.validate_compiled_offline(after).map_err(redact_err)?;
    }
    let preview = if scope.is_some() {
        validated.first()
    } else {
        resolve_global_script_preview_profile(backend, None)
            .ok()
            .and_then(|target| {
                validated
                    .iter()
                    .find(|(id, _, _)| id == &target.id)
                    .or_else(|| validated.first())
            })
    };
    let diff = preview.map(|(_, before, after)| {
        let sensitive = backend.sensitive_values();
        compute_script_diff_summary(
            &crate::config::redact_yaml_value(before),
            &crate::config::redact_yaml_value(after),
            &backend.config.secret,
            &sensitive_refs(&sensitive),
        )
    });
    drop(validated);

    backend.mcp.shared_state().revalidate_write(auth)?;
    let now = current_unix_timestamp();
    backend.execute_script_command(
        AppCommand::PublishScriptDraft {
            id: scope.cloned(),
            source: script,
            expected_revision,
        },
        now,
    )?;
    let reloaded = previous_enabled
        && backend.engine.is_some()
        && backend
            .profiles
            .selected()
            .is_some_and(|selected| scope.is_none_or(|id| selected == id));
    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    let after_fingerprint = compute_profile_script_fingerprint(backend, scope)?.unwrap_or_default();
    let after_state = backend.profiles.script(scope)?;
    let (kind, target_name, summary) = match &profile {
        Some(p) => (
            "profile_script",
            p.name.as_str(),
            format!("Published script draft for profile '{}'", p.name),
        ),
        None => (
            "global_script",
            "global",
            "Published global script draft".into(),
        ),
    };
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        kind,
        scope.map_or("global", ProfileId::as_str),
        summary.clone(),
        after_fingerprint,
        McpUndoPayload::ProfileScript {
            scope: scope.cloned(),
            target_name: target_name.to_owned(),
            previous_published: previous.published,
            previous_draft: previous.draft,
            previous_enabled,
            previous_enabled_override,
        },
    );
    Ok(McpSetScriptOutput {
        scope: scope_label,
        profile_id: scope.map(|id| id.as_str().to_owned()),
        profile_name: profile.map(|p| p.name),
        enabled: after_state.active.is_some(),
        has_draft: after_state.has_draft,
        revision: after_state.revision,
        reloaded,
        snapshot_id,
        diff,
        summary,
    })
}

fn generate_unique_profile_id(backend: &Backend, name: &str) -> Result<ProfileId, AppError> {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let base = slug.trim_matches('-');
    let base = if base.is_empty() {
        "local-profile"
    } else {
        base
    };
    let existing: BTreeSet<&str> = backend
        .profiles
        .list()
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    if !existing.contains(base) {
        return ProfileId::parse(base);
    }
    for suffix in 2..10_000u32 {
        let candidate = format!("{base}-{suffix}");
        if candidate.len() <= 64 && !existing.contains(candidate.as_str()) {
            return ProfileId::parse(candidate);
        }
    }
    Err(AppError::new(
        ErrorCode::Conflict,
        "Could not allocate a unique profile ID",
    ))
}

pub(super) fn generate_composed_profile_id(backend: &Backend) -> Result<ProfileId, AppError> {
    let existing: BTreeSet<String> = backend
        .profiles
        .list()
        .iter()
        .map(|profile| profile.id.as_str().to_owned())
        .collect();
    for _ in 0..16 {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to generate composed profile ID: {error}"),
            )
        })?;
        let candidate = format!("composed-{}", hex::encode(bytes));
        if !existing.contains(&candidate) {
            return ProfileId::parse(&candidate);
        }
    }
    Err(AppError::new(
        ErrorCode::Conflict,
        "Could not allocate a unique composed profile ID",
    ))
}

fn resolve_next_update_policy(
    source: &ProfileSource,
    current: &UpdatePolicy,
    auto_update_enabled: Option<bool>,
    update_interval_minutes: Option<u64>,
) -> Result<UpdatePolicy, AppError> {
    if !matches!(source, ProfileSource::Remote { .. }) {
        if auto_update_enabled == Some(true) || update_interval_minutes.is_some() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Only remote profiles support automatic subscription updates",
            ));
        }
        return Ok(UpdatePolicy::Manual);
    }
    if let Some(mins) = update_interval_minutes {
        if auto_update_enabled == Some(false) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Cannot specify update_interval_minutes while setting auto_update_enabled=false",
            ));
        }
        if !(1..=MAX_REMOTE_UPDATE_INTERVAL_MINUTES).contains(&mins) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "update_interval_minutes must be between 1 and {MAX_REMOTE_UPDATE_INTERVAL_MINUTES}"
                ),
            ));
        }
        return Ok(UpdatePolicy::Interval { seconds: mins * 60 });
    }
    match auto_update_enabled {
        Some(false) => Ok(UpdatePolicy::Manual),
        Some(true) => match current {
            UpdatePolicy::Interval { seconds } if *seconds >= 60 => Ok(current.clone()),
            _ => Ok(UpdatePolicy::Interval {
                seconds: DEFAULT_REMOTE_UPDATE_INTERVAL_MINUTES * 60,
            }),
        },
        None => Ok(current.clone()),
    }
}

fn current_network_settings_summary(
    backend: &mut Backend,
) -> Result<McpNetworkSettingsSummary, AppError> {
    let sensitive = backend.sensitive_values();
    network_settings_summary_with_refs(backend, &sensitive_refs(&sensitive))
}

fn network_settings_summary_with_refs(
    backend: &mut Backend,
    sensitive: &[&str],
) -> Result<McpNetworkSettingsSummary, AppError> {
    let core = backend.profiles.network_settings()?;
    let dns_yaml = redact_dns_yaml(backend, &core.dns_yaml, sensitive);
    let system_proxy_enabled = backend
        .system_proxy
        .state()
        .ok()
        .as_ref()
        .map(SystemProxyState::unified_enabled)
        .unwrap_or_else(|| backend.settings.system_proxy_enabled());
    let tun_enabled = backend
        .engine
        .as_mut()
        .and_then(|engine| engine.runtime.network_settings().ok())
        .map(|net| net.tun_enabled)
        .unwrap_or_else(|| backend.tun_lease.is_some());
    Ok(McpNetworkSettingsSummary {
        mixed_port: core.mixed_port,
        allow_lan: core.allow_lan,
        ipv6: core.ipv6,
        unified_delay: core.unified_delay,
        log_level: core.log_level,
        dns_override_enabled: core.dns_override,
        dns_yaml,
        system_proxy_enabled,
        tun_enabled,
    })
}

fn high_impact_warning(reasons: &[&str]) -> Option<String> {
    (!reasons.is_empty()).then(|| {
        format!(
            "{}。请先向用户展示改动并确认后再传入 confirmed: true 重新调用。",
            reasons.join("；")
        )
    })
}

fn handle_update_network_settings(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpUpdateNetworkSettingsInput,
) -> Result<ProfileWrite<McpUpdateNetworkSettingsOutput>, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let any_field = input.mixed_port.is_some()
        || input.allow_lan.is_some()
        || input.ipv6.is_some()
        || input.unified_delay.is_some()
        || input.log_level.is_some()
        || input.system_proxy_enabled.is_some()
        || input.tun_enabled.is_some()
        || input.dns_override_enabled.is_some()
        || input.dns_yaml.is_some();
    if !any_field {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one network setting to update",
        ));
    }

    let current_core = backend.profiles.network_settings()?;
    let current_summary = current_network_settings_summary(backend)?;
    let current_system_proxy = current_summary.system_proxy_enabled;
    let current_tun = current_summary.tun_enabled;

    let mut next_core = current_core.clone();
    if let Some(port) = input.mixed_port {
        next_core.mixed_port = port;
    }
    if let Some(allow_lan) = input.allow_lan {
        next_core.allow_lan = allow_lan;
    }
    if let Some(ipv6) = input.ipv6 {
        next_core.ipv6 = ipv6;
    }
    if let Some(unified_delay) = input.unified_delay {
        next_core.unified_delay = unified_delay;
    }
    if let Some(log_level) = input.log_level {
        next_core.log_level = log_level.trim().to_ascii_lowercase();
    }
    if let Some(dns_override) = input.dns_override_enabled {
        next_core.dns_override = dns_override;
    }
    if let Some(dns_yaml) = input.dns_yaml {
        reject_unresolved_dns_placeholders(&dns_yaml)?;
        next_core.dns_yaml = dns_yaml;
    }
    next_core.validate()?;

    let next_system_proxy = input.system_proxy_enabled.unwrap_or(current_system_proxy);
    let next_tun = input.tun_enabled.unwrap_or(current_tun);
    if next_tun && backend.config.channel.is_dev() {
        return Err(crate::identity::dev_restriction());
    }

    let mut changes_summary = Vec::new();
    let mut high_impact_reasons = Vec::new();
    if next_core.mixed_port != current_core.mixed_port {
        changes_summary.push(format!(
            "mixed_port: {} -> {}",
            current_core.mixed_port, next_core.mixed_port
        ));
        high_impact_reasons.push("修改代理端口 mixed_port 可能导致现有连接与本 AI 会话短暂中断");
    }
    if next_core.allow_lan != current_core.allow_lan {
        changes_summary.push(format!(
            "allow_lan: {} -> {}",
            current_core.allow_lan, next_core.allow_lan
        ));
        if next_core.allow_lan {
            high_impact_reasons.push("开启 allow_lan 将把本地代理端口暴露到局域网");
        }
    }
    if next_core.ipv6 != current_core.ipv6 {
        changes_summary.push(format!("ipv6: {} -> {}", current_core.ipv6, next_core.ipv6));
    }
    if next_core.unified_delay != current_core.unified_delay {
        changes_summary.push(format!(
            "unified_delay: {} -> {}",
            current_core.unified_delay, next_core.unified_delay
        ));
    }
    if next_core.log_level != current_core.log_level {
        changes_summary.push(format!(
            "log_level: {} -> {}",
            current_core.log_level, next_core.log_level
        ));
    }
    if next_core.dns_override != current_core.dns_override {
        changes_summary.push(format!(
            "dns_override_enabled: {} -> {}",
            current_core.dns_override, next_core.dns_override
        ));
        high_impact_reasons.push("开关 DNS 覆写会改变系统域名解析，可能导致网络连接短暂中断");
    }
    if next_core.dns_yaml != current_core.dns_yaml {
        changes_summary.push("dns_yaml: updated".into());
        if next_core.dns_override {
            high_impact_reasons.push("修改生效中的 DNS 覆写规则可能导致域名解析中断");
        }
    }
    if next_system_proxy != current_system_proxy {
        changes_summary.push(format!(
            "system_proxy_enabled: {} -> {}",
            current_system_proxy, next_system_proxy
        ));
        high_impact_reasons.push("开关系统代理可能导致当前网络连接及本 AI 会话短暂中断");
    }
    if next_tun != current_tun {
        changes_summary.push(format!("tun_enabled: {} -> {}", current_tun, next_tun));
        high_impact_reasons
            .push("开关 TUN 虚拟网卡会重建系统路由表，可能导致当前网络连接及本 AI 会话短暂中断");
    }

    let confirmed = input.confirmed.unwrap_or(false);
    let impact_warning = high_impact_warning(&high_impact_reasons);
    let is_high_impact = impact_warning.is_some();

    if is_high_impact && !confirmed {
        return Ok(ProfileWrite::Immediate(McpUpdateNetworkSettingsOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning,
            changes_summary,
            current_settings: current_summary,
            snapshot_id: None,
            summary: "High-impact network setting change requires user confirmation".into(),
        }));
    }

    if changes_summary.is_empty() {
        return Ok(ProfileWrite::Immediate(McpUpdateNetworkSettingsOutput {
            applied: true,
            needs_confirmation: false,
            risk: "low".into(),
            impact_warning: None,
            changes_summary,
            current_settings: current_summary,
            snapshot_id: None,
            summary: "No network settings changed".into(),
        }));
    }

    let recover = super::rule_job::recovering_port(backend) && next_core != current_core;
    if recover && next_tun && !current_tun {
        return Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "Mihomo core is not running; cannot enable TUN mode",
        ));
    }
    let command = AppCommand::UpdateCoreNetworkSettings {
        settings: next_core.clone(),
    };
    let finish = move |backend: &mut Backend| {
        if let Err(mut error) =
            apply_network_settings_transactional(backend, &next_core, next_system_proxy, next_tun)
        {
            if recover && let Err(rollback) = backend.update_core_network(current_core) {
                error.message.push_str(&format!(
                    "; rollback of network settings failed: {}",
                    rollback.message
                ));
            }
            return Err(error);
        }
        let after_fingerprint = compute_network_settings_fingerprint(backend)?;
        let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
            "network_settings",
            "network",
            format!("Updated network settings ({})", changes_summary.join(", ")),
            after_fingerprint,
            McpUndoPayload::NetworkSettings {
                previous_core: current_core,
                previous_system_proxy_enabled: current_system_proxy,
                previous_tun_enabled: current_tun,
            },
        );
        let updated_summary = current_network_settings_summary(backend)?;
        Ok(McpUpdateNetworkSettingsOutput {
            applied: true,
            needs_confirmation: false,
            risk: if is_high_impact { "high" } else { "low" }.into(),
            impact_warning: is_high_impact.then(|| {
                "已应用高风险网络设置变更；如出现连通性问题可调用 verge_revert_last_change 还原。"
                    .into()
            }),
            summary: format!("Updated network settings: {}", changes_summary.join(", ")),
            changes_summary,
            current_settings: updated_summary,
            snapshot_id,
        })
    };
    if recover {
        return Ok(ProfileWrite::Apply(
            Box::new(command),
            Box::new(move |backend, _| finish(backend)),
        ));
    }
    let output = finish(backend)?;
    tray_state.invalidate();
    Ok(ProfileWrite::Immediate(output))
}

fn check_undo_target(
    backend: &mut Backend,
    entry: &crate::mcp::undo::McpUndoEntry,
) -> Result<(), AppError> {
    let current_fingerprint = compute_current_undo_target_fingerprint(backend, &entry.payload)?;
    if current_fingerprint.as_deref() != Some(entry.after_fingerprint.as_str()) {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!(
                "Cannot revert snapshot '{}' ({}): target '{}' has changed since the AI write (e.g. edited via Verge UI, refreshed from subscription, or recreated with the same ID)",
                entry.id, entry.change_kind, entry.target
            ),
        ));
    }

    Ok(())
}

fn handle_revert_last_change(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    entry: crate::mcp::undo::McpUndoEntry,
) -> Result<McpRevertChangeOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    check_undo_target(backend, &entry)?;
    let summary = match &entry.payload {
        McpUndoPayload::ProfileYaml {
            profile_id,
            profile_name,
            previous_yaml,
        } => {
            execute_profile_write_via_pipeline(
                backend,
                AppCommand::UpdateProfileYaml {
                    id: profile_id.clone(),
                    yaml: previous_yaml.clone(),
                },
            )?;
            backend.refresh_sensitive_values();
            format!("Reverted YAML of profile '{profile_name}'")
        }
        McpUndoPayload::CreateLocalProfile {
            profile_id,
            profile_name,
            previous_selected,
        } => {
            if backend.profiles.selected() == Some(profile_id) {
                if let Some(prev) = previous_selected {
                    execute_profile_write_via_pipeline(
                        backend,
                        AppCommand::SelectProfile { id: prev.clone() },
                    )?;
                } else if backend.engine.is_none() {
                    backend.profiles.clear_selection()?;
                } else {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Cannot revert active newly created profile without a previous profile to switch back to",
                    ));
                }
            }
            backend.profiles.delete(profile_id)?;
            backend.refresh_sensitive_values();
            format!("Reverted creation of local profile '{profile_name}'")
        }
        McpUndoPayload::ProfileScript {
            scope,
            target_name,
            previous_published,
            previous_draft,
            previous_enabled,
            previous_enabled_override,
        } => {
            let effective_override =
                match (*previous_enabled_override, previous_published.is_some()) {
                    (None, true) if !*previous_enabled => Some(false),
                    (other, _) => other,
                };
            backend.restore_profile_script_state_atomically(
                scope.as_ref(),
                previous_published.clone(),
                previous_draft.clone(),
                effective_override,
            )?;
            if scope.is_some() {
                format!("Reverted script for profile '{target_name}'")
            } else {
                "Reverted global profile script".into()
            }
        }
        McpUndoPayload::ProfileMeta { previous_profile } => {
            let now = current_unix_timestamp();
            backend.execute_script_command(
                AppCommand::UpdateProfileDetails {
                    id: previous_profile.id.clone(),
                    name: previous_profile.name.clone(),
                    source: previous_profile.source.clone(),
                    update_policy: previous_profile.update_policy.clone(),
                    user_agent: previous_profile.user_agent.clone(),
                },
                now,
            )?;
            format!("Reverted metadata of profile '{}'", previous_profile.name)
        }
        McpUndoPayload::MergeConfig {
            previous_merge_yaml,
            previous_merge_enabled_override,
        } => {
            if *previous_merge_enabled_override == Some(false) {
                backend.profiles.validate_agent_global_pipeline_toggle(
                    &PipelineConfig::default(),
                    "agent global merge undo",
                )?;
            } else {
                backend
                    .profiles
                    .validate_agent_merge_update(previous_merge_yaml)?;
            }
            let current_yaml = backend.profiles.merge_yaml()?;
            if current_yaml == *previous_merge_yaml
                && let Some(enabled) = *previous_merge_enabled_override
            {
                backend.execute_mcp_merge_enabled(enabled)?;
            } else {
                backend.execute_mcp_merge_write(
                    previous_merge_yaml,
                    *previous_merge_enabled_override,
                )?;
            }
            "Reverted global pipeline configuration".into()
        }
        McpUndoPayload::ProfileMergeConfig {
            profile_id,
            previous_merge_yaml,
            previous_merge_enabled_override,
        } => {
            if *previous_merge_enabled_override == Some(false) {
                backend.profiles.validate_agent_profile_pipeline_toggle(
                    profile_id,
                    &PipelineConfig::default(),
                    "agent profile merge undo",
                )?;
            } else {
                backend.profiles.validate_agent_profile_merge_update(
                    profile_id,
                    previous_merge_yaml,
                    "agent profile merge undo",
                )?;
            }
            let current_yaml = backend.profiles.profile_merge_yaml(profile_id)?;
            if current_yaml == *previous_merge_yaml
                && let Some(enabled) = *previous_merge_enabled_override
            {
                backend.execute_mcp_profile_merge_enabled(profile_id, enabled)?;
            } else {
                backend.execute_mcp_profile_merge_write(
                    profile_id,
                    previous_merge_yaml,
                    *previous_merge_enabled_override,
                )?;
            }
            format!(
                "Reverted profile merge configuration for '{}'",
                profile_id.as_str()
            )
        }
        McpUndoPayload::NetworkSettings {
            previous_core,
            previous_system_proxy_enabled,
            previous_tun_enabled,
        } => {
            apply_network_settings_transactional(
                backend,
                previous_core,
                *previous_system_proxy_enabled,
                *previous_tun_enabled,
            )?;
            "Reverted network settings to previous snapshot".into()
        }
        McpUndoPayload::SystemProxy { .. } => {
            unreachable!("SystemProxy undo runs through isolated worker thread")
        }
        McpUndoPayload::Automation {
            previous_observe,
            previous_active_probes,
            previous_failover_policy,
            previous_network_scenes,
        } => {
            apply_automation_transactional(
                backend,
                *previous_observe,
                *previous_active_probes,
                previous_failover_policy,
                previous_network_scenes,
            )?;
            "Reverted automation settings to previous snapshot".into()
        }
        McpUndoPayload::TailscaleSettings { previous_tailscale } => {
            let mut core = backend.profiles.network_settings()?;
            *core.tailscale = previous_tailscale.clone();
            backend.update_core_network(core)?;
            "Reverted Tailscale settings to previous snapshot".into()
        }
        McpUndoPayload::AppSettings {
            previous_theme,
            previous_accent_color,
            previous_language,
            previous_log_limit,
            previous_update_channel,
            previous_auto_update_checks,
            previous_global_hotkey,
            previous_tailremote_targets,
        } => {
            let current_hotkey = backend.settings.get().global_hotkey.clone();
            let mut next = backend.settings.get().clone();
            next.theme = *previous_theme;
            next.accent_color = *previous_accent_color;
            next.language = previous_language.clone();
            next.log_limit = *previous_log_limit;
            next.update_channel = *previous_update_channel;
            next.auto_update_checks = *previous_auto_update_checks;
            next.global_hotkey = previous_global_hotkey.clone();
            next.tailremote_targets = previous_tailremote_targets.clone();
            backend.settings.update(next)?;
            if &current_hotkey != previous_global_hotkey {
                backend.queue_hotkey_sync(previous_global_hotkey.as_deref());
            }
            broadcast_app_settings(backend, server, "Reverted application settings");
            "Reverted application settings to previous snapshot".into()
        }
        McpUndoPayload::TapCaptureConfig { previous_config } => {
            if backend.settings.get().tap.scope_mode != crate::tap::TapScopeMode::AllHttp
                && previous_config.scope_mode == crate::tap::TapScopeMode::AllHttp
            {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "Cannot automatically revert MitM capture scope from 'targeted' back to 'all_http'; call tap_update_scope with scope_mode='all_http' and confirmed=true after user confirmation",
                ));
            }
            backend.update_tap_config(previous_config.clone())?;
            "Reverted MitM capture scope configuration to previous snapshot".into()
        }
        McpUndoPayload::TapRuleset { .. } => {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "MitM ruleset revert must run asynchronously via verge-tapd",
            ));
        }
        McpUndoPayload::NodePool {
            previous_nodes,
            previous_hidden_refs,
        } => {
            let revision =
                backend.restore_node_pool(previous_nodes.clone(), previous_hidden_refs.clone())?;
            format!("Reverted manual node pool to previous snapshot (revision {revision})")
        }
        McpUndoPayload::RuleSets {
            previous_custom_rulesets,
        } => {
            let paths = backend.profiles.paths();
            let (references, unreadable) = backend.rule_set_references();
            if !unreadable.is_empty() {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!(
                        "Cannot undo rule sets change while composed recipes are unreadable: {}",
                        unreadable.join(", ")
                    ),
                ));
            }
            let current_custom = crate::config::rulesets::load_custom(&paths)?;
            let restored_ids: std::collections::HashSet<&str> = previous_custom_rulesets
                .iter()
                .map(|r| r.id.as_str())
                .collect();
            for rule in &current_custom {
                if !restored_ids.contains(rule.id.as_str())
                    && let Some(profiles) = references.get(&rule.id)
                    && !profiles.is_empty()
                {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "Cannot undo rule set '{}' because it is referenced by composed profile(s): {}",
                            rule.id,
                            profiles.join(", ")
                        ),
                    ));
                }
            }
            crate::config::rulesets::replace_custom(&paths, previous_custom_rulesets)?;
            "Reverted custom rule sets to previous snapshot".into()
        }
        McpUndoPayload::NetworkTestConfig {
            previous_sites,
            previous_ip_provider,
        } => {
            apply_network_test_config_transactional(
                backend,
                previous_sites,
                previous_ip_provider,
            )?;
            broadcast_network_test_state(backend, server);
            "Reverted network test configuration to previous snapshot".into()
        }
    };

    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    Ok(finish_undo(backend, entry, summary))
}

fn finish_undo(
    backend: &Backend,
    entry: crate::mcp::undo::McpUndoEntry,
    summary: String,
) -> McpRevertChangeOutput {
    let remaining_snapshots = backend.mcp.shared_state().remove_undo_snapshot(&entry.id);
    McpRevertChangeOutput {
        reverted: true,
        snapshot_id: entry.id,
        change_kind: entry.change_kind,
        target: entry.target,
        remaining_snapshots,
        summary,
    }
}

fn apply_network_settings_transactional(
    backend: &mut Backend,
    target_core: &crate::domain::CoreNetworkSettings,
    target_system_proxy: bool,
    target_tun: bool,
) -> Result<(), AppError> {
    let before_core = backend.profiles.network_settings()?;
    let before_summary = current_network_settings_summary(backend)?;
    let before_system_proxy = before_summary.system_proxy_enabled;
    let before_tun = before_summary.tun_enabled;

    let core_changed = target_core != &before_core;
    let system_proxy_changed = target_system_proxy != before_system_proxy;
    let tun_changed = target_tun != before_tun;

    if tun_changed && target_tun {
        if backend.config.channel.is_dev() {
            return Err(crate::identity::dev_restriction());
        }
        if backend.engine.is_none() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "Mihomo core is not running; cannot enable TUN mode",
            ));
        }
    }

    if core_changed {
        backend.update_core_network(target_core.clone())?;
    }
    if system_proxy_changed
        && let Err(mut err) = backend.execute_system_proxy(SystemProxyCommand::SetEnabled {
            enabled: target_system_proxy,
        })
    {
        if core_changed && let Err(rollback_err) = backend.update_core_network(before_core) {
            err.message.push_str(&format!(
                "; rollback of core network settings failed: {}",
                rollback_err.message
            ));
        }
        return Err(err);
    }
    if tun_changed {
        let mut rt_net = backend
            .engine
            .as_mut()
            .and_then(|engine| engine.runtime.network_settings().ok())
            .unwrap_or(NetworkSettings {
                tun_enabled: before_tun,
                dns_enabled: target_core.dns_override,
                ipv6_enabled: target_core.ipv6,
            });
        rt_net.tun_enabled = target_tun;
        if let Err(mut err) = backend.set_tun_network(&rt_net) {
            if system_proxy_changed
                && let Err(rollback_err) =
                    backend.execute_system_proxy(SystemProxyCommand::SetEnabled {
                        enabled: before_system_proxy,
                    })
            {
                err.message.push_str(&format!(
                    "; rollback of system proxy state failed: {}",
                    rollback_err.message
                ));
            }
            if core_changed && let Err(rollback_err) = backend.update_core_network(before_core) {
                err.message.push_str(&format!(
                    "; rollback of core network settings failed: {}",
                    rollback_err.message
                ));
            }
            return Err(err);
        }
    }
    Ok(())
}

fn sha256_json<T: serde::Serialize>(tag: &str, payload: &T) -> Result<String, AppError> {
    let bytes = serde_json::to_vec(&(tag, payload))
        .map_err(|err| AppError::new(ErrorCode::StorageFailed, err.to_string()))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn compute_profile_yaml_fingerprint(
    backend: &Backend,
    id: &ProfileId,
) -> Result<Option<String>, AppError> {
    if !backend.profiles.list().iter().any(|p| &p.id == id) {
        return Ok(None);
    }
    let instance_meta = backend.profiles.profile_instance_meta(id);
    let yaml = backend.profiles.yaml(id)?;
    sha256_json("profile_yaml:v1", &(id.as_str(), instance_meta, yaml)).map(Some)
}

fn compute_create_local_profile_fingerprint(
    backend: &Backend,
    id: &ProfileId,
) -> Result<Option<String>, AppError> {
    let Some(profile) = backend.profiles.list().iter().find(|p| &p.id == id) else {
        return Ok(None);
    };
    let instance_meta = backend.profiles.profile_instance_meta(id);
    let yaml = backend.profiles.yaml(id)?;
    let script_state = backend.profiles.load_script_state(Some(id))?;
    let script_enabled = backend.profiles.script_enabled(Some(id))?;
    let script_enabled_override = backend.profiles.script_enabled_override(Some(id));
    let pipeline_revision = backend.profiles.profile_pipeline_revision(id)?;
    sha256_json(
        "create_local_profile:v2",
        &(
            id.as_str(),
            instance_meta,
            &profile.name,
            &profile.source,
            yaml,
            &script_state.published,
            &script_state.draft,
            script_enabled,
            script_enabled_override,
            pipeline_revision,
        ),
    )
    .map(Some)
}

fn compute_profile_script_fingerprint(
    backend: &Backend,
    scope: Option<&ProfileId>,
) -> Result<Option<String>, AppError> {
    let scope_meta = match scope {
        Some(id) => {
            if !backend.profiles.list().iter().any(|p| &p.id == id) {
                return Ok(None);
            }
            Some((
                id.as_str().to_owned(),
                backend.profiles.profile_instance_meta(id),
            ))
        }
        None => None,
    };
    let state = backend.profiles.load_script_state(scope)?;
    let enabled = backend.profiles.script_enabled(scope)?;
    let enabled_override = backend.profiles.script_enabled_override(scope);
    sha256_json(
        "profile_script:v2",
        &(
            scope_meta,
            &state.published,
            &state.draft,
            enabled,
            enabled_override,
        ),
    )
    .map(Some)
}

fn compute_profile_meta_fingerprint(
    backend: &Backend,
    id: &ProfileId,
) -> Result<Option<String>, AppError> {
    let Some(profile) = backend.profiles.list().iter().find(|p| &p.id == id) else {
        return Ok(None);
    };
    let instance_meta = backend.profiles.profile_instance_meta(id);
    sha256_json(
        "profile_meta:v1",
        &(
            id.as_str(),
            instance_meta,
            &profile.name,
            &profile.source,
            &profile.update_policy,
            &profile.user_agent,
        ),
    )
    .map(Some)
}

fn compute_merge_config_fingerprint(backend: &Backend) -> Result<String, AppError> {
    let merge_yaml = backend.profiles.merge_yaml()?;
    let enabled = backend.profiles.global_merge_enabled();
    let enabled_override = backend.profiles.global_merge_enabled_override();
    sha256_json("merge_config:v2", &(merge_yaml, enabled, enabled_override))
}

fn compute_profile_merge_config_fingerprint(
    backend: &Backend,
    profile_id: &ProfileId,
) -> Result<String, AppError> {
    let instance_meta = backend.profiles.profile_instance_meta(profile_id);
    let merge_yaml = backend.profiles.profile_merge_yaml(profile_id)?;
    let enabled = backend.profiles.profile_merge_enabled(profile_id);
    let enabled_override = backend.profiles.profile_merge_enabled_override(profile_id);
    sha256_json(
        "profile_merge_config:v3",
        &(
            profile_id.as_str(),
            instance_meta,
            merge_yaml,
            enabled,
            enabled_override,
        ),
    )
}

fn compute_network_settings_fingerprint(backend: &mut Backend) -> Result<String, AppError> {
    let core = backend.profiles.network_settings()?;
    let summary = current_network_settings_summary(backend)?;
    sha256_json(
        "network_settings:v1",
        &(&core, summary.system_proxy_enabled, summary.tun_enabled),
    )
}

fn compute_system_proxy_fingerprint(backend: &mut Backend) -> Result<String, AppError> {
    let settings = (*backend.settings.get().system_proxy).clone();
    let verge_enabled = verge_system_proxy_enabled(backend);
    let state_summary = probe_system_proxy_state(
        &mut backend.system_proxy,
        backend.settings.system_proxy_enabled(),
    );
    compute_system_proxy_fingerprint_from_parts(&settings, verge_enabled, &state_summary)
}

pub(super) fn compute_system_proxy_fingerprint_from_parts(
    settings: &SystemProxySettings,
    verge_enabled: bool,
    state_summary: &McpSystemProxyStateSummary,
) -> Result<String, AppError> {
    sha256_json("system_proxy:v2", &(settings, verge_enabled, state_summary))
}

fn compute_automation_fingerprint(backend: &Backend) -> Result<String, AppError> {
    let opt = backend.optimization.snapshot();
    let scenes = &backend.settings.get().network_scenes;
    sha256_json(
        "automation:v1",
        &(opt.observe, opt.active_probes, &opt.failover_policy, scenes),
    )
}

fn compute_tailscale_settings_fingerprint(backend: &Backend) -> Result<String, AppError> {
    let core = backend.profiles.network_settings()?;
    sha256_json("tailscale_settings:v1", &core.tailscale)
}

fn compute_app_settings_fingerprint(backend: &Backend) -> Result<String, AppError> {
    let settings = backend.settings.get();
    sha256_json(
        "app_settings:v2",
        &(
            settings.theme,
            settings.accent_color,
            &settings.language,
            settings.log_limit,
            settings.update_channel,
            settings.auto_update_checks,
            &settings.global_hotkey,
            &settings.tailremote_targets,
        ),
    )
}

fn compute_current_undo_target_fingerprint(
    backend: &mut Backend,
    payload: &McpUndoPayload,
) -> Result<Option<String>, AppError> {
    match payload {
        McpUndoPayload::ProfileYaml { profile_id, .. } => {
            compute_profile_yaml_fingerprint(backend, profile_id)
        }
        McpUndoPayload::CreateLocalProfile { profile_id, .. } => {
            compute_create_local_profile_fingerprint(backend, profile_id)
        }
        McpUndoPayload::ProfileScript { scope, .. } => {
            compute_profile_script_fingerprint(backend, scope.as_ref())
        }
        McpUndoPayload::ProfileMeta { previous_profile } => {
            compute_profile_meta_fingerprint(backend, &previous_profile.id)
        }
        McpUndoPayload::MergeConfig { .. } => compute_merge_config_fingerprint(backend).map(Some),
        McpUndoPayload::ProfileMergeConfig { profile_id, .. } => {
            match compute_profile_merge_config_fingerprint(backend, profile_id) {
                Ok(fp) => Ok(Some(fp)),
                Err(error) if error.code == ErrorCode::NotFound => Ok(None),
                Err(error) => Err(error),
            }
        }
        McpUndoPayload::NetworkSettings { .. } => {
            compute_network_settings_fingerprint(backend).map(Some)
        }
        McpUndoPayload::SystemProxy { .. } => compute_system_proxy_fingerprint(backend).map(Some),
        McpUndoPayload::Automation { .. } => compute_automation_fingerprint(backend).map(Some),
        McpUndoPayload::TailscaleSettings { .. } => {
            compute_tailscale_settings_fingerprint(backend).map(Some)
        }
        McpUndoPayload::AppSettings { .. } => compute_app_settings_fingerprint(backend).map(Some),
        McpUndoPayload::TapCaptureConfig { .. } => {
            compute_tap_capture_config_fingerprint(backend).map(Some)
        }
        McpUndoPayload::TapRuleset { .. } => Ok(None),
        McpUndoPayload::NodePool { .. } => Ok(Some(compute_node_pool_fingerprint(backend))),
        McpUndoPayload::RuleSets { .. } => compute_rulesets_fingerprint(backend).map(Some),
        McpUndoPayload::NetworkTestConfig { .. } => {
            compute_network_test_config_fingerprint(backend).map(Some)
        }
    }
}

fn extract_named_entries(
    value: &serde_yaml::Value,
    key: &str,
) -> BTreeMap<String, serde_yaml::Value> {
    let mut out = BTreeMap::new();
    let Some(seq) = value
        .as_mapping()
        .and_then(|map| map.get(serde_yaml::Value::String(key.into())))
        .and_then(serde_yaml::Value::as_sequence)
    else {
        return out;
    };
    for item in seq {
        if let Some(name) = item
            .as_mapping()
            .and_then(|m| m.get(serde_yaml::Value::String("name".into())))
            .and_then(serde_yaml::Value::as_str)
        {
            out.insert(name.to_owned(), crate::config::redact_yaml_value(item));
        }
    }
    out
}

fn diff_named_entries(
    before: &BTreeMap<String, serde_yaml::Value>,
    after: &BTreeMap<String, serde_yaml::Value>,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();
    for (name, after_val) in after {
        match before.get(name) {
            None => added.push(name.clone()),
            Some(before_val) if before_val != after_val => modified.push(name.clone()),
            Some(_) => {}
        }
    }
    for name in before.keys() {
        if !after.contains_key(name) {
            removed.push(name.clone());
        }
    }
    (added, removed, modified)
}

fn extract_rule_lines(value: &serde_yaml::Value) -> Vec<String> {
    value
        .as_mapping()
        .and_then(|map| map.get(serde_yaml::Value::String("rules".into())))
        .and_then(serde_yaml::Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn compute_script_diff_summary(
    before: &serde_yaml::Value,
    after: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> McpScriptDiffSummary {
    let (proxy_count_before, proxy_group_count_before, rule_count_before) =
        crate::config::summarize_yaml_counts(before);
    let (proxy_count_after, proxy_group_count_after, rule_count_after) =
        crate::config::summarize_yaml_counts(after);

    let before_proxies = extract_named_entries(before, "proxies");
    let after_proxies = extract_named_entries(after, "proxies");
    let (proxies_added, proxies_removed, proxies_modified) =
        diff_named_entries(&before_proxies, &after_proxies);
    let scrub_list = |items: Vec<String>| -> Vec<String> {
        items
            .into_iter()
            .map(|item| {
                crate::application::redact_sensitive_text(&item, secret, extra_sensitive)
                    .into_owned()
            })
            .collect()
    };
    let proxies_added = scrub_list(proxies_added);
    let proxies_removed = scrub_list(proxies_removed);
    let proxies_modified = scrub_list(proxies_modified);

    let before_groups = extract_named_entries(before, "proxy-groups");
    let after_groups = extract_named_entries(after, "proxy-groups");
    let (proxy_groups_added, proxy_groups_removed, proxy_groups_modified) =
        diff_named_entries(&before_groups, &after_groups);
    let proxy_groups_added = scrub_list(proxy_groups_added);
    let proxy_groups_removed = scrub_list(proxy_groups_removed);
    let proxy_groups_modified = scrub_list(proxy_groups_modified);

    let before_rules = extract_rule_lines(before);
    let after_rules = extract_rule_lines(after);
    let before_set: BTreeSet<&str> = before_rules.iter().map(String::as_str).collect();
    let after_set: BTreeSet<&str> = after_rules.iter().map(String::as_str).collect();
    let rules_added_sample: Vec<String> = after_rules
        .iter()
        .filter(|line| !before_set.contains(line.as_str()))
        .take(MAX_RULE_DIFF_SAMPLES)
        .map(|line| {
            crate::application::redact_sensitive_text(line, secret, extra_sensitive).into_owned()
        })
        .collect();
    let rules_removed_sample: Vec<String> = before_rules
        .iter()
        .filter(|line| !after_set.contains(line.as_str()))
        .take(MAX_RULE_DIFF_SAMPLES)
        .map(|line| {
            crate::application::redact_sensitive_text(line, secret, extra_sensitive).into_owned()
        })
        .collect();

    let before_map = before.as_mapping();
    let after_map = after.as_mapping();
    let mut all_keys = BTreeSet::new();
    for map in [before_map, after_map].into_iter().flatten() {
        for key in map.keys() {
            if let Some(name) = key.as_str() {
                all_keys.insert(name.to_owned());
            }
        }
    }
    let mut changed_top_level_keys = Vec::new();
    for key in all_keys {
        let yaml_key = serde_yaml::Value::String(key.clone());
        let b = before_map.and_then(|m| m.get(&yaml_key));
        let a = after_map.and_then(|m| m.get(&yaml_key));
        if b != a {
            changed_top_level_keys.push(key);
        }
    }

    let mut lines = Vec::new();
    lines.push(format!(
        "proxies: {proxy_count_before} -> {proxy_count_after} (+{} / -{} / ~{})",
        proxies_added.len(),
        proxies_removed.len(),
        proxies_modified.len()
    ));
    if !proxies_added.is_empty() {
        lines.push(format!("  + proxies: {}", proxies_added.join(", ")));
    }
    if !proxies_removed.is_empty() {
        lines.push(format!("  - proxies: {}", proxies_removed.join(", ")));
    }
    if !proxies_modified.is_empty() {
        lines.push(format!("  ~ proxies: {}", proxies_modified.join(", ")));
    }
    lines.push(format!(
        "proxy-groups: {proxy_group_count_before} -> {proxy_group_count_after} (+{} / -{} / ~{})",
        proxy_groups_added.len(),
        proxy_groups_removed.len(),
        proxy_groups_modified.len()
    ));
    if !proxy_groups_added.is_empty() {
        lines.push(format!("  + groups: {}", proxy_groups_added.join(", ")));
    }
    if !proxy_groups_removed.is_empty() {
        lines.push(format!("  - groups: {}", proxy_groups_removed.join(", ")));
    }
    if !proxy_groups_modified.is_empty() {
        lines.push(format!("  ~ groups: {}", proxy_groups_modified.join(", ")));
    }
    lines.push(format!("rules: {rule_count_before} -> {rule_count_after}"));
    for rule in &rules_added_sample {
        lines.push(format!("  + rule: {rule}"));
    }
    for rule in &rules_removed_sample {
        lines.push(format!("  - rule: {rule}"));
    }
    if !changed_top_level_keys.is_empty() {
        lines.push(format!(
            "changed top-level keys: {}",
            changed_top_level_keys.join(", ")
        ));
    }
    let joined = lines.join("\n");
    let scrubbed =
        crate::application::redact_sensitive_text(&joined, secret, extra_sensitive).into_owned();
    let diff_preview = if scrubbed.len() <= MAX_DIFF_PREVIEW_BYTES {
        scrubbed
    } else {
        let mut end = MAX_DIFF_PREVIEW_BYTES;
        while end > 0 && !scrubbed.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}\n... (truncated)", &scrubbed[..end])
    };

    McpScriptDiffSummary {
        proxy_count_before,
        proxy_count_after,
        proxies_added,
        proxies_removed,
        proxies_modified,
        proxy_group_count_before,
        proxy_group_count_after,
        proxy_groups_added,
        proxy_groups_removed,
        proxy_groups_modified,
        rule_count_before,
        rule_count_after,
        rules_added_sample,
        rules_removed_sample,
        changed_top_level_keys,
        diff_preview,
    }
}
fn active_profile_summary(backend: &Backend) -> Option<McpActiveProfileSummary> {
    let selected = backend.profiles.selected()?;
    backend
        .profiles
        .list()
        .iter()
        .find(|p| &p.id == selected)
        .map(|p| McpActiveProfileSummary {
            id: p.id.as_str().to_owned(),
            name: p.name.clone(),
        })
}

fn format_run_mode(mode: RunMode) -> String {
    match mode {
        RunMode::Rule => "rule".into(),
        RunMode::Global => "global".into(),
        RunMode::Direct => "direct".into(),
    }
}

fn format_proxies_snapshot(snapshot: crate::domain::ProxySnapshot) -> McpProxiesOutput {
    let groups = snapshot
        .groups
        .into_iter()
        .map(|group| {
            let members: Vec<McpProxyNodeSummary> = group
                .members
                .into_iter()
                .map(|member_name| {
                    let details = snapshot.proxies.get(&member_name);
                    McpProxyNodeSummary {
                        name: member_name,
                        kind: details
                            .map(|d| d.kind.clone())
                            .unwrap_or_else(|| "Unknown".into()),
                        delay_ms: details.and_then(|d| d.delay),
                    }
                })
                .collect();
            McpProxyGroupSummary {
                name: group.name,
                kind: group.kind,
                selected: group.selected,
                member_count: members.len(),
                members,
            }
        })
        .collect();
    McpProxiesOutput { groups }
}

fn validate_delay_inputs(
    target: &str,
    url: Option<&str>,
    timeout_ms: Option<u32>,
) -> Result<(String, String, u32), AppError> {
    let target = target.trim();
    if target.is_empty() || target.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "proxy or group name must be non-empty",
        ));
    }
    let url = crate::mcp::security::validate_mcp_public_http_url(
        url.unwrap_or(DEFAULT_DELAY_URL),
        false,
        "delay-test URL",
    )?;
    let timeout_ms = timeout_ms.unwrap_or(DEFAULT_DELAY_TIMEOUT_MS);
    if !(MIN_DELAY_TIMEOUT_MS..=MAX_DELAY_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("timeout_ms must be between {MIN_DELAY_TIMEOUT_MS} and {MAX_DELAY_TIMEOUT_MS}"),
        ));
    }
    Ok((target.to_owned(), url, timeout_ms))
}

fn contains_redaction_placeholder(text: &str) -> bool {
    text.contains("[REDACTED]")
        || text.contains("[REDACTED_URL]")
        || text.contains("[REDACTED_SECRET]")
        || text.contains("[REDACTED TAILSCALE CREDENTIAL]")
        || text.contains("[REDACTED JS:")
}

fn yaml_contains_redaction_placeholder(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(s) => contains_redaction_placeholder(s),
        serde_yaml::Value::Sequence(items) => items.iter().any(yaml_contains_redaction_placeholder),
        serde_yaml::Value::Mapping(map) => map.iter().any(|(k, v)| {
            yaml_contains_redaction_placeholder(k) || yaml_contains_redaction_placeholder(v)
        }),
        serde_yaml::Value::Tagged(tagged) => yaml_contains_redaction_placeholder(&tagged.value),
        _ => false,
    }
}

fn reject_unresolved_dns_placeholders(dns_yaml: &str) -> Result<(), AppError> {
    if contains_redaction_placeholder(dns_yaml) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "dns_yaml contains unresolved '[REDACTED]' placeholder; supply real resolver endpoints instead of echoing redacted output",
        ));
    }
    if let Ok(parsed) = serde_yaml::from_str::<serde_yaml::Value>(dns_yaml)
        && yaml_contains_redaction_placeholder(&parsed)
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "dns_yaml contains unresolved '[REDACTED]' placeholder; supply real resolver endpoints instead of echoing redacted output",
        ));
    }
    Ok(())
}

fn probe_group_members(
    members: &[String],
    probe: impl Fn(&str) -> Result<u32, AppError> + Sync + std::panic::RefUnwindSafe,
) -> Vec<McpGroupDelayItem> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let next = AtomicUsize::new(0);
    let ordered = std::sync::Mutex::new(vec![None; members.len()]);
    thread::scope(|scope| {
        for _ in 0..members.len().min(6) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(node) = members.get(index) else {
                        break;
                    };
                    // Previously a failed thread join omitted only that member.
                    let Ok(result) = std::panic::catch_unwind(|| probe(node)) else {
                        continue;
                    };
                    let item = match result {
                        Ok(delay_ms) => McpGroupDelayItem {
                            proxy: node.clone(),
                            delay_ms: Some(delay_ms),
                            reachable: true,
                            error: None,
                        },
                        Err(err) => McpGroupDelayItem {
                            proxy: node.clone(),
                            delay_ms: None,
                            reachable: false,
                            error: Some(err.message),
                        },
                    };
                    ordered.lock().unwrap()[index] = Some(item);
                }
            });
        }
    });
    ordered
        .into_inner()
        .unwrap()
        .into_iter()
        .flatten()
        .collect()
}

#[test]
fn group_delay_workers_preserve_member_order_and_probe_errors() {
    let members: Vec<_> = (0..19).map(|i| format!("node-{i}")).collect();
    let workers = std::sync::Mutex::new(std::collections::HashSet::new());
    let results = probe_group_members(&members, |node| {
        workers.lock().unwrap().insert(thread::current().id());
        if node == "node-7" {
            Err(AppError::new(ErrorCode::ProxyDelayFailed, "unreachable"))
        } else {
            Ok(15)
        }
    });
    assert!(workers.into_inner().unwrap().len() <= 6);
    assert_eq!(results.len(), members.len());
    for (index, item) in results.iter().enumerate() {
        assert_eq!(item.proxy, members[index]);
        assert_eq!(item.reachable, index != 7);
        assert_eq!(item.delay_ms, (index != 7).then_some(15));
        assert_eq!(item.error.as_deref(), (index == 7).then_some("unreachable"));
    }
}

fn test_proxy_delay_blocking(
    config: &super::BackendConfig,
    proxy: &str,
    url: &str,
    timeout_ms: u32,
) -> Result<u32, AppError> {
    let mut runtime = config.build_runtime()?;
    let snapshot = runtime.proxy_groups()?;
    let provider = snapshot.delay_provider(proxy)?;
    runtime.delay_with_provider(provider, proxy, url, timeout_ms)
}

#[test]
fn mcp_delay_routes_mixed_groups_and_single_probes_by_source() {
    use std::io::{BufRead, BufReader, Write};

    let (_dir, config) = super::runtime_tests::fixture();
    #[cfg(unix)]
    let listener = {
        std::fs::create_dir_all(config.internal_socket().parent().unwrap()).unwrap();
        std::os::unix::net::UnixListener::bind(config.internal_socket()).unwrap()
    };
    #[cfg(not(unix))]
    let listener = std::net::TcpListener::bind(config.controller).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        // One snapshot per operation, two probes for the group and one single probe.
        for _ in 0..7 {
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(connection) => break connection,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "missing controller request");
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let request = lines.next().unwrap().unwrap();
            while !lines.next().unwrap().unwrap().is_empty() {}
            let body = match request.as_str() {
                "GET /proxies HTTP/1.1" => {
                    r#"{"proxies":{
                    "Route":{"all":["Local","Remote","Duplicate"]},"Local":{"type":"Direct"}
                }}"#
                }
                "GET /providers/proxies HTTP/1.1" => {
                    r#"{"providers":{
                    "Feed A":{"vehicleType":"HTTP","proxies":[{"name":"Remote"},{"name":"Duplicate"},{"name":"Local"}]},
                    "Feed B":{"vehicleType":"File","proxies":[{"name":"Duplicate"}]}
                }}"#
                }
                "GET /proxies/Local/delay?timeout=3000&url=https%3A%2F%2Fexample%2Einvalid HTTP/1.1" => {
                    r#"{"delay":40}"#
                }
                "GET /providers/proxies/Feed%20A/Remote/healthcheck?timeout=3000&url=https%3A%2F%2Fexample%2Einvalid HTTP/1.1" => {
                    r#"{"delay":20}"#
                }
                _ => panic!("unexpected controller request: {request}"),
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });

    let url = "https://example.invalid";
    let report = test_group_delay_blocking(&config, "Route", url, 3000).unwrap();
    assert_eq!((report.tested_count, report.reachable_count), (3, 2));
    assert_eq!(report.results[0].proxy, "Remote");
    assert_eq!(report.results[0].delay_ms, Some(20));
    assert_eq!(report.results[1].proxy, "Local");
    assert_eq!(report.results[1].delay_ms, Some(40));
    assert_eq!(report.results[2].proxy, "Duplicate");
    assert!(
        report.results[2]
            .error
            .as_ref()
            .unwrap()
            .contains("ambiguous")
    );
    assert_eq!(
        test_proxy_delay_blocking(&config, "Remote", url, 3000).unwrap(),
        20
    );
    server.join().unwrap();
}

fn test_group_delay_blocking(
    config: &super::BackendConfig,
    group_name: &str,
    url: &str,
    timeout_ms: u32,
) -> Result<McpGroupDelayOutput, AppError> {
    let mut runtime = config.build_runtime()?;
    let snapshot = runtime.proxy_groups()?;
    let Some(group) = snapshot
        .groups
        .iter()
        .find(|entry| entry.name == group_name)
    else {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("Proxy group '{group_name}' not found"),
        ));
    };
    let tested_count = group.members.len();
    let mut results = probe_group_members(&group.members, |node| {
        let provider = snapshot.delay_provider(node)?;
        config
            .build_runtime()?
            .delay_with_provider(provider, node, url, timeout_ms)
    });
    results.sort_by(|a, b| match (a.delay_ms, b.delay_ms) {
        (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.proxy.cmp(&b.proxy)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.proxy.cmp(&b.proxy),
    });
    let reachable_count = results.iter().filter(|item| item.reachable).count();
    Ok(McpGroupDelayOutput {
        group: group_name.to_owned(),
        url: url.to_owned(),
        timeout_ms,
        tested_count,
        reachable_count,
        results,
    })
}

fn select_fastest_candidate_blocking(
    config: &super::BackendConfig,
    group_name: &str,
    retest: bool,
) -> Result<(String, u32, usize), AppError> {
    if retest {
        let report = test_group_delay_blocking(
            config,
            group_name,
            DEFAULT_DELAY_URL,
            DEFAULT_DELAY_TIMEOUT_MS,
        )?;
        let best = report
            .results
            .iter()
            .find_map(|item| {
                item.delay_ms
                    .filter(|d| *d > 0)
                    .map(|d| (item.proxy.clone(), d))
            })
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ProxyDelayFailed,
                    format!("No reachable proxy nodes found in group '{group_name}'"),
                )
            })?;
        return Ok((best.0, best.1, report.tested_count));
    }
    let mut runtime = config.build_runtime()?;
    let snapshot = runtime.proxy_groups()?;
    let Some(group) = snapshot
        .groups
        .into_iter()
        .find(|entry| entry.name == group_name)
    else {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("Proxy group '{group_name}' not found"),
        ));
    };
    let candidates_considered = group.members.len();
    let best = group
        .members
        .into_iter()
        .filter_map(|member| {
            snapshot
                .proxies
                .get(&member)
                .and_then(|details| details.delay)
                .filter(|delay| *delay > 0)
                .map(|delay| (member, delay))
        })
        .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::ProxyDelayFailed,
                format!(
                    "No recorded latency available in group '{group_name}'; retry with retest=true"
                ),
            )
        })?;
    Ok((best.0, best.1, candidates_considered))
}

pub(super) fn format_helper_status(
    status: HelperStatus,
    secret: &str,
    sensitive: &[String],
) -> McpHelperStatus {
    match status {
        HelperStatus::NotInstalled => McpHelperStatus::NotInstalled,
        HelperStatus::Ready {
            protocol_version,
            helper_version,
            bundled_version,
            upgrade_available,
        } => McpHelperStatus::Ready {
            protocol_version,
            helper_version,
            bundled_version,
            upgrade_available,
        },
        HelperStatus::Incompatible {
            message,
            reason,
            protocol_version,
            helper_version,
        } => {
            let refs = sensitive_refs(sensitive);
            McpHelperStatus::Incompatible {
                message: crate::application::redact_sensitive_text(&message, secret, &refs)
                    .into_owned(),
                reason: reason.map(|r| r.as_str().to_owned()),
                protocol_version,
                helper_version,
            }
        }
    }
}

fn format_update_channel(channel: crate::application::signed_update::Channel) -> &'static str {
    match channel {
        crate::application::signed_update::Channel::Stable => "stable",
        crate::application::signed_update::Channel::Beta => "beta",
    }
}

fn parse_update_channel(
    raw: &str,
) -> Result<crate::application::signed_update::Channel, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "stable" => Ok(crate::application::signed_update::Channel::Stable),
        "beta" => Ok(crate::application::signed_update::Channel::Beta),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unsupported update_channel '{other}'; expected 'stable' or 'beta'"),
        )),
    }
}

fn format_tun_failure_alert(backend: &Backend) -> Option<McpTunFailureAlert> {
    let alert = backend.tun_failure_alert.as_ref()?;
    Some(McpTunFailureAlert {
        id: alert.id,
        reason: alert.reason.as_str().to_owned(),
        initial_detail: backend.redact_log_text(&alert.initial_detail),
        last_error: backend.redact_log_text(&alert.last_error),
        attempts: alert.attempts,
        backoff_seconds: alert.backoff_seconds.clone(),
        occurred_at: alert.occurred_at,
        diagnostics: backend.redact_log_text(&alert.diagnostics),
    })
}

fn sanitize_quarantine_rel_path(data_dir: &std::path::Path, raw: &str) -> String {
    use std::path::Component;

    let path = std::path::Path::new(raw);
    let relative = path.strip_prefix(data_dir).unwrap_or(path);
    // MCP paths use '/' even when the notice contains native Windows paths.
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_string_lossy()),
            Component::CurDir => {}
            _ => {
                return path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
    parts.join("/")
}

fn format_startup_config_quarantine(backend: &Backend) -> Option<McpStartupConfigQuarantine> {
    let notice = backend.startup_config_quarantine.as_ref()?;
    let data_dir = &backend.config.data_dir;
    Some(McpStartupConfigQuarantine {
        backup_dir: backend
            .redact_log_text(&sanitize_quarantine_rel_path(data_dir, &notice.backup_dir)),
        files: notice
            .files
            .iter()
            .map(|f| backend.redact_log_text(&sanitize_quarantine_rel_path(data_dir, f)))
            .collect(),
    })
}

fn format_desktop_capabilities(backend: &Backend) -> McpDesktopCapabilities {
    let caps = &backend.desktop_capabilities;
    let desktop_kind = match caps.desktop_kind {
        crate::domain::DesktopEnvironmentKind::Native => "native",
        crate::domain::DesktopEnvironmentKind::Gnome => "gnome",
        crate::domain::DesktopEnvironmentKind::Kde => "kde",
        crate::domain::DesktopEnvironmentKind::Unknown => "unknown",
    }
    .to_owned();
    McpDesktopCapabilities {
        system_proxy_supported: caps.system_proxy_supported,
        desktop_kind,
        detected_desktop: caps
            .detected_desktop
            .as_deref()
            .map(|d| backend.redact_log_text(d)),
        global_hotkey_uses_portal: caps.global_hotkey_uses_portal,
    }
}

fn format_global_hotkey_status(backend: &Backend) -> McpGlobalHotkeyStatus {
    let status = &backend.global_hotkey_status;
    let backend_kind = match status.backend {
        crate::domain::GlobalHotkeyBackendKind::Native => "native",
        crate::domain::GlobalHotkeyBackendKind::X11 => "x11",
        crate::domain::GlobalHotkeyBackendKind::WaylandPortal => "wayland_portal",
    }
    .to_owned();
    let state = match status.state {
        crate::domain::GlobalHotkeyState::Disabled => "disabled",
        crate::domain::GlobalHotkeyState::PendingAuthorization => "pending_authorization",
        crate::domain::GlobalHotkeyState::Active => "active",
        crate::domain::GlobalHotkeyState::PermissionDenied => "permission_denied",
        crate::domain::GlobalHotkeyState::Unsupported => "unsupported",
        crate::domain::GlobalHotkeyState::Failed => "failed",
    }
    .to_owned();
    McpGlobalHotkeyStatus {
        backend: backend_kind,
        state,
        active_trigger: status.active_trigger.clone(),
        detail: status.detail.as_deref().map(|d| backend.redact_log_text(d)),
    }
}

fn broadcast_app_settings(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    summary: &str,
) {
    let response = crate::ui::UiResponse::Profile {
        request: AppCommand::GetApplicationSettings,
        result: Ok(crate::domain::AppCommandResult {
            output: AppCommandOutput::ApplicationSettings(Box::new(backend.settings_snapshot())),
            summary: summary.to_owned(),
        }),
    };
    tray::send_response(server, response);
}

fn external_controller_summary(
    core: Option<&crate::domain::CoreNetworkSettings>,
) -> McpExternalControllerSummary {
    let controller = core
        .map(|net| net.external_controller.clone())
        .unwrap_or_default();
    McpExternalControllerSummary {
        enabled: controller.enabled,
        address: controller.address,
        has_secret: !controller.secret.trim().is_empty(),
    }
}

fn redact_dns_yaml(backend: &Backend, raw_dns_yaml: &str, sensitive: &[&str]) -> String {
    crate::config::redact_dns_yaml_str(
        raw_dns_yaml,
        &backend.config.secret,
        sensitive,
        DEFAULT_PROFILE_YAML_MAX_CHARS,
    )
    .unwrap_or_else(|_| {
        let url_scrubbed = crate::config::redact_dns_urls_in_text(raw_dns_yaml);
        crate::application::redact_sensitive_text(&url_scrubbed, &backend.config.secret, sensitive)
            .into_owned()
    })
}

fn tailscale_settings_summary(ts: &TailscaleSettings) -> McpTailscaleSettingsSummary {
    McpTailscaleSettingsSummary {
        enabled: ts.enabled,
        hostname: ts.hostname.clone(),
        route_ips: ts.route_ips,
        magic_dns: ts.magic_dns,
        subnets: ts.subnets.iter().map(ToString::to_string).collect(),
        exit_node: ts.exit_node.map(|ip| ip.to_string()),
    }
}

fn verge_system_proxy_enabled(backend: &Backend) -> bool {
    backend.settings.system_proxy_enabled() || backend.proxy_session.target.is_some()
}

pub(super) fn redact_pac_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return "[REDACTED_URL]".into();
    };
    let Some(host_str) = parsed.host_str() else {
        return "[REDACTED_URL]".into();
    };
    let is_loopback = match parsed.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    if is_loopback && !has_userinfo && !has_query {
        return trimmed.to_owned();
    }
    let mut out = format!("{}://{host_str}", parsed.scheme());
    if let Some(port) = parsed.port() {
        out.push_str(&format!(":{port}"));
    }
    let has_path = !matches!(parsed.path(), "" | "/");
    if has_path {
        out.push_str("/[REDACTED]");
    } else if parsed.path() == "/" {
        out.push('/');
    }
    if has_query || (has_userinfo && !has_path) {
        out.push_str("?[REDACTED]");
    }
    out
}

fn summarize_system_proxy_settings(
    sp: &SystemProxySettings,
    pac_script_redacted: String,
) -> McpSystemProxySettingsSummary {
    McpSystemProxySettingsSummary {
        host: sp.host.clone(),
        bypass: sp.bypass.clone(),
        effective_bypass: sp.effective_bypass(),
        use_default_bypass: sp.use_default_bypass,
        validate_bypass: sp.validate_bypass,
        pac_mode: sp.pac_mode,
        pac_script: pac_script_redacted,
        guard_enabled: sp.guard_enabled,
        guard_interval_secs: sp.guard_interval_secs,
    }
}

pub(super) fn summarize_system_proxy_state(live: SystemProxyState) -> McpSystemProxyStateSummary {
    let enabled = live.unified_enabled();
    let services = live
        .services
        .into_iter()
        .map(|svc| {
            let manual_enabled_count = [svc.web.enabled, svc.secure_web.enabled, svc.socks.enabled]
                .into_iter()
                .filter(|v| *v)
                .count();
            let auto_valid = svc.auto_proxy.enabled
                && svc
                    .auto_proxy
                    .url
                    .as_deref()
                    .is_some_and(|url| !url.is_empty());
            let partial_enabled = if svc.auto_proxy.enabled {
                !auto_valid || manual_enabled_count > 0
            } else {
                manual_enabled_count > 0 && manual_enabled_count < 3
            };
            McpSystemProxyServiceStatus {
                service: svc.service,
                http: McpProxyProtocolStatus {
                    enabled: svc.web.enabled,
                    host: svc.web.endpoint.host,
                    port: svc.web.endpoint.port,
                },
                https: McpProxyProtocolStatus {
                    enabled: svc.secure_web.enabled,
                    host: svc.secure_web.endpoint.host,
                    port: svc.secure_web.endpoint.port,
                },
                socks: McpProxyProtocolStatus {
                    enabled: svc.socks.enabled,
                    host: svc.socks.endpoint.host,
                    port: svc.socks.endpoint.port,
                },
                auto_proxy: McpAutoProxyStatus {
                    enabled: svc.auto_proxy.enabled,
                    url: svc.auto_proxy.url.map(|u| redact_pac_url(&u)),
                },
                bypass: svc.bypass,
                partial_enabled,
            }
        })
        .collect();
    McpSystemProxyStateSummary {
        enabled,
        recovery_pending: live.recovery_pending,
        services,
    }
}

fn probe_system_proxy_state<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut crate::application::PlatformSystemProxy<P>,
    persisted_enabled: bool,
) -> McpSystemProxyStateSummary {
    match proxy.state() {
        Ok(live) => summarize_system_proxy_state(live),
        Err(_) => McpSystemProxyStateSummary {
            enabled: persisted_enabled,
            recovery_pending: proxy.recovery_pending(),
            services: Vec::new(),
        },
    }
}

fn isolated_platform_system_proxy(
    recovery_path: &std::path::Path,
    helper_socket: &std::path::Path,
    log_tx: std::sync::mpsc::SyncSender<crate::domain::LogEvent>,
    services: Vec<String>,
) -> Result<
    crate::application::PlatformSystemProxy<
        crate::platform::MacSystemProxy<crate::platform::SystemProxyRunner>,
    >,
    AppError,
> {
    crate::application::PlatformSystemProxy::new(
        crate::platform::MacSystemProxy::system_with_helper(recovery_path, helper_socket)
            .with_log_sender(log_tx),
        services,
    )
}

fn spawn_get_system_proxy(
    backend: &Backend,
    reply: oneshot::Sender<Result<McpSystemProxyOutput, AppError>>,
) {
    let sp = (*backend.settings.get().system_proxy).clone();
    let pac_script_redacted = backend.redact_log_text(&sp.pac_script);
    let persisted_enabled = backend.settings.system_proxy_enabled();
    let services = backend.system_proxy.managed_services().to_vec();
    let recovery_path = backend.config.recovery_path.clone();
    let helper_socket = backend.config.helper_socket.clone();
    let log_tx = backend.proxy_log_tx.clone();
    let settings = summarize_system_proxy_settings(&sp, pac_script_redacted);
    thread::spawn(move || {
        let state = match isolated_platform_system_proxy(
            &recovery_path,
            &helper_socket,
            log_tx,
            services,
        ) {
            Ok(mut proxy) => probe_system_proxy_state(&mut proxy, persisted_enabled),
            Err(_) => McpSystemProxyStateSummary {
                enabled: persisted_enabled,
                recovery_pending: false,
                services: Vec::new(),
            },
        };
        let _ = reply.send(Ok(McpSystemProxyOutput { settings, state }));
    });
}

fn is_wildcard_all_bypass_entry(entry: &str) -> bool {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return false;
    }
    if matches!(trimmed, "0.0.0.0/0" | "::/0") {
        return true;
    }
    trimmed.contains('*') && trimmed.chars().all(|ch| matches!(ch, '*' | '.'))
}

fn resolve_active_mixed_port(
    backend: &Backend,
    target_settings: &SystemProxySettings,
) -> Result<u16, AppError> {
    if backend.engine.is_none() {
        return Err(backend.runtime_unavailable());
    }
    let selected = backend
        .profiles
        .selected()
        .ok_or_else(|| backend.runtime_unavailable())?;
    let port = backend.active_system_proxy_mixed_endpoint(selected)?.port;
    target_settings.validate()?;
    if !target_settings.pac_mode {
        target_settings.endpoint(port)?;
    }
    backend.verify_system_proxy_port(&target_settings.host, port)?;
    Ok(port)
}

pub(super) fn apply_system_proxy_worker<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut crate::application::PlatformSystemProxy<P>,
    settings_store: &mut crate::config::FileSettingsStore,
    session: &mut super::system_proxy::ProxySession,
    data_dir: &std::path::Path,
    target_settings: &SystemProxySettings,
    target_enabled: bool,
    mixed_port: Option<u16>,
) -> Result<(), AppError> {
    target_settings.validate()?;
    let before_app_settings = settings_store.get().clone();
    let before_settings = (*before_app_settings.system_proxy).clone();
    let before_enabled = settings_store.system_proxy_enabled() || session.target.is_some();
    let settings_changed = target_settings != &before_settings;
    let enabled_changed = target_enabled != before_enabled;
    let had_pac = session.pac.is_some();

    let build_target = |session: &mut super::system_proxy::ProxySession| -> Result<
        crate::domain::SystemProxyTarget,
        AppError,
    > {
        let port = mixed_port.ok_or_else(|| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                "Mihomo core is not running; cannot apply active system proxy",
            )
        })?;
        if target_settings.pac_mode {
            let script = target_settings.render_pac(port);
            if let Some(pac) = &session.pac {
                pac.set_script(script);
            } else {
                session.pac = Some(crate::platform::PacServer::start(script)?);
            }
            Ok(crate::domain::SystemProxyTarget::Pac {
                url: session.pac.as_ref().unwrap().url(),
            })
        } else {
            Ok(crate::domain::SystemProxyTarget::Manual {
                endpoint: target_settings.endpoint(port)?,
                bypass: target_settings.effective_bypass(),
            })
        }
    };

    if enabled_changed && target_enabled {
        let target = build_target(session)?;
        if settings_changed
            && let Err(err) = super::system_proxy::save_proxy_preferences(
                proxy,
                settings_store,
                target_settings,
                None,
                data_dir,
            )
            .map_err(AppError::from)
        {
            if !had_pac && session.target.is_none() {
                session.pac = None;
            }
            return Err(err);
        }
        match session.enable_and_remember(proxy, settings_store, &target) {
            Ok(_) => {
                session.target = Some(target);
                session.sync_recovery_watcher();
                if !target_settings.pac_mode {
                    session.pac = None;
                }
            }
            Err(mut err) => {
                if !had_pac && session.target.is_none() {
                    session.pac = None;
                }
                if settings_changed
                    && let Err(rollback_err) = settings_store.update(before_app_settings)
                {
                    err.message.push_str(&format!(
                        "; rollback of system_proxy settings failed: {}",
                        rollback_err.message
                    ));
                }
                return Err(err);
            }
        }
    } else if enabled_changed && !target_enabled {
        if settings_changed {
            super::system_proxy::save_proxy_preferences(
                proxy,
                settings_store,
                target_settings,
                None,
                data_dir,
            )
            .map_err(AppError::from)?;
        }
        if let Err(mut err) =
            super::system_proxy::disable_and_remember(proxy, settings_store, session)
        {
            if settings_changed
                && let Err(rollback_err) = settings_store.update(before_app_settings)
            {
                err.message.push_str(&format!(
                    "; rollback of system_proxy settings failed: {}",
                    rollback_err.message
                ));
            }
            return Err(err);
        }
    } else if settings_changed {
        let target = if session.target.is_some() {
            Some(build_target(session)?)
        } else {
            None
        };
        if let Err(err) = super::system_proxy::save_proxy_preferences(
            proxy,
            settings_store,
            target_settings,
            target.as_ref(),
            data_dir,
        )
        .map_err(AppError::from)
        {
            if !had_pac && session.target.is_none() {
                session.pac = None;
            }
            return Err(err);
        }
        session.target = target;
        session.sync_recovery_watcher();
        if !target_settings.pac_mode {
            session.pac = None;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn start_revert_system_proxy_job(
    backend: &mut Backend,
    event_tx: &Sender<DaemonEvent>,
    auth: AuthContext,
    snapshot_id: String,
    change_kind: String,
    target: String,
    expected_after_fingerprint: String,
    previous_settings: SystemProxySettings,
    previous_enabled: bool,
    reply: oneshot::Sender<Result<McpRevertChangeOutput, AppError>>,
) {
    if backend.proxy_job_running {
        let _ = reply.send(Err(AppError::new(
            ErrorCode::Conflict,
            "System proxy is already switching",
        )));
        return;
    }
    if backend.optimization.verifying() {
        let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
        return;
    }
    if backend.config.channel.is_dev() {
        let _ = reply.send(Err(crate::identity::dev_restriction()));
        return;
    }
    let current_settings = (*backend.settings.get().system_proxy).clone();
    let current_enabled = verge_system_proxy_enabled(backend);
    let settings_changed = previous_settings != current_settings;
    let enabled_changed = previous_enabled != current_enabled;
    let needs_port = (enabled_changed && previous_enabled)
        || (!enabled_changed && settings_changed && backend.proxy_session.target.is_some());
    let mixed_port = if needs_port {
        match resolve_active_mixed_port(backend, &previous_settings) {
            Ok(port) => Some(port),
            Err(err) => {
                let _ = reply.send(Err(err));
                return;
            }
        }
    } else {
        None
    };

    let mut session = std::mem::take(&mut backend.proxy_session);
    let mut settings_store = backend.settings.clone();
    backend.proxy_job_running = true;
    backend.optimization.invalidate();

    let explicit_services = backend.explicit_services;
    let mut managed_services = backend.system_proxy.managed_services().to_vec();
    let recovery_path = backend.config.recovery_path.clone();
    let helper_socket = backend.config.helper_socket.clone();
    let log_tx = backend.proxy_log_tx.clone();
    let data_dir = backend.config.data_dir.clone();
    let mcp_state = backend.mcp.shared_state();
    let commit_tx = event_tx.clone();

    thread::spawn(move || {
        let mut refreshed_services = None;
        let result = (|| -> Result<(), AppError> {
            mcp_state.revalidate_write(&auth)?;
            let mut proxy = isolated_platform_system_proxy(
                &recovery_path,
                &helper_socket,
                log_tx,
                managed_services.clone(),
            )?;
            let current_state_summary =
                probe_system_proxy_state(&mut proxy, settings_store.system_proxy_enabled());
            let current_fingerprint = compute_system_proxy_fingerprint_from_parts(
                &current_settings,
                current_enabled,
                &current_state_summary,
            )?;
            if current_fingerprint != expected_after_fingerprint {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!(
                        "Cannot revert snapshot '{snapshot_id}' ({change_kind}): target '{target}' has changed since the AI write (e.g. edited via Verge UI, refreshed from subscription, or recreated with the same ID)"
                    ),
                ));
            }
            if !explicit_services && previous_enabled && !current_enabled {
                let mut probe = crate::platform::MacSystemProxy::system_with_helper(
                    &recovery_path,
                    &helper_socket,
                );
                if let Ok(active) = probe.active_network_services()
                    && !active.is_empty()
                {
                    managed_services = active.clone();
                    proxy.set_managed_services(active.clone());
                    refreshed_services = Some(active);
                }
            }
            mcp_state.revalidate_write(&auth)?;
            apply_system_proxy_worker(
                &mut proxy,
                &mut settings_store,
                &mut session,
                &data_dir,
                &previous_settings,
                previous_enabled,
                mixed_port,
            )
        })();
        session.last_guard = Some(Instant::now());
        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
            DaemonMcpCommit::FinishRevertSystemProxy {
                auth,
                snapshot_id,
                change_kind,
                target,
                settings: settings_store,
                session,
                refreshed_services,
                result,
                reply,
            },
        )));
    });
}

fn handle_update_system_proxy_task(
    backend: &mut Backend,
    event_tx: &Sender<DaemonEvent>,
    auth: AuthContext,
    input: McpUpdateSystemProxyInput,
    reply: oneshot::Sender<Result<McpUpdateSystemProxyOutput, AppError>>,
) {
    if let Err(err) = backend.mcp.shared_state().revalidate_write(&auth) {
        let _ = reply.send(Err(err));
        return;
    }
    let any_field = input.enabled.is_some()
        || input.host.is_some()
        || input.bypass.is_some()
        || input.add_bypass.is_some()
        || input.remove_bypass.is_some()
        || input.use_default_bypass.is_some()
        || input.validate_bypass.is_some()
        || input.pac_mode.is_some()
        || input.pac_script.is_some()
        || input.guard_enabled.is_some()
        || input.guard_interval_secs.is_some();
    if !any_field {
        let _ = reply.send(Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one system proxy field to update",
        )));
        return;
    }
    if input.bypass.is_some() && (input.add_bypass.is_some() || input.remove_bypass.is_some()) {
        let _ = reply.send(Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot combine 'bypass' with 'add_bypass' or 'remove_bypass'",
        )));
        return;
    }
    if let (Some(add_list), Some(remove_list)) = (&input.add_bypass, &input.remove_bypass) {
        let remove_set: BTreeSet<&str> = remove_list.iter().map(String::as_str).collect();
        if add_list
            .iter()
            .any(|item| remove_set.contains(item.as_str()))
        {
            let _ = reply.send(Err(AppError::new(
                ErrorCode::InvalidInput,
                "An entry cannot appear in both 'add_bypass' and 'remove_bypass'",
            )));
            return;
        }
    }
    if backend.config.channel.is_dev() {
        let _ = reply.send(Err(crate::identity::dev_restriction()));
        return;
    }

    let current_settings = (*backend.settings.get().system_proxy).clone();
    let current_enabled = verge_system_proxy_enabled(backend);
    let mut next_settings = current_settings.clone();
    if let Some(host) = input.host {
        next_settings.host = host.trim().to_owned();
    }
    if let Some(use_default_bypass) = input.use_default_bypass {
        next_settings.use_default_bypass = use_default_bypass;
    }
    if let Some(validate_bypass) = input.validate_bypass {
        next_settings.validate_bypass = validate_bypass;
    }
    if let Some(pac_mode) = input.pac_mode {
        next_settings.pac_mode = pac_mode;
    }
    if let Some(pac_script) = input.pac_script {
        next_settings.pac_script = pac_script;
    }
    if let Some(guard_enabled) = input.guard_enabled {
        next_settings.guard_enabled = guard_enabled;
    }
    if let Some(guard_interval_secs) = input.guard_interval_secs {
        next_settings.guard_interval_secs = guard_interval_secs;
    }
    match input.bypass {
        Some(list) => {
            next_settings.bypass = list;
        }
        None => {
            if let Some(remove_list) = input.remove_bypass {
                let remove_set: BTreeSet<&str> = remove_list.iter().map(String::as_str).collect();
                next_settings
                    .bypass
                    .retain(|entry| !remove_set.contains(entry.as_str()));
            }
            if let Some(add_list) = input.add_bypass {
                for entry in add_list {
                    if !next_settings.bypass.contains(&entry) {
                        next_settings.bypass.push(entry);
                    }
                }
            }
        }
    };
    if let Err(err) = next_settings.validate() {
        let _ = reply.send(Err(err));
        return;
    }

    let next_enabled = input.enabled.unwrap_or(current_enabled);
    let mut changes_summary = Vec::new();
    let mut high_impact_reasons = Vec::new();

    if next_enabled != current_enabled {
        changes_summary.push(format!("enabled: {} -> {}", current_enabled, next_enabled));
        high_impact_reasons.push("开关系统代理可能导致当前网络连接及本 AI 会话短暂中断");
    }
    if next_settings.host != current_settings.host {
        changes_summary.push(format!(
            "host: {} -> {}",
            current_settings.host, next_settings.host
        ));
        high_impact_reasons.push("修改代理主机 host 可能影响所有系统代理连接");
    }
    if next_settings.pac_mode != current_settings.pac_mode {
        changes_summary.push(format!(
            "pac_mode: {} -> {}",
            current_settings.pac_mode, next_settings.pac_mode
        ));
        high_impact_reasons.push("切换 PAC / 手动代理模式可能导致当前网络连接短暂中断");
    }
    if next_settings.pac_script != current_settings.pac_script {
        changes_summary.push("pac_script: updated".into());
        high_impact_reasons.push("修改 PAC 脚本会改变系统代理路由逻辑，可能导致网络连接中断");
    }
    if next_settings.use_default_bypass != current_settings.use_default_bypass {
        changes_summary.push(format!(
            "use_default_bypass: {} -> {}",
            current_settings.use_default_bypass, next_settings.use_default_bypass
        ));
        if !next_settings.use_default_bypass {
            high_impact_reasons
                .push("关闭默认绕过列表可能使 localhost 与局域网流量经过代理并中断连接");
        }
    }
    let introduced_wildcard_all = next_settings.bypass.iter().any(|entry| {
        is_wildcard_all_bypass_entry(entry) && !current_settings.bypass.contains(entry)
    });
    let cleared_all_custom_bypass =
        !current_settings.bypass.is_empty() && next_settings.bypass.is_empty();
    let empty_effective_bypass = next_settings.effective_bypass().is_empty();
    if next_settings.bypass != current_settings.bypass {
        changes_summary.push(format!(
            "bypass: {} -> {} entries",
            current_settings.bypass.len(),
            next_settings.bypass.len()
        ));
        if introduced_wildcard_all {
            high_impact_reasons
                .push("绕过列表引入全通配项（如 `*` / `*.*`）会导致几乎所有流量绕过系统代理");
        }
        if cleared_all_custom_bypass || empty_effective_bypass {
            high_impact_reasons.push("清空全部自定义代理绕过列表可能使原有直连地址改为走代理");
        }
    }
    if next_settings.validate_bypass != current_settings.validate_bypass {
        changes_summary.push(format!(
            "validate_bypass: {} -> {}",
            current_settings.validate_bypass, next_settings.validate_bypass
        ));
    }
    if next_settings.guard_enabled != current_settings.guard_enabled {
        changes_summary.push(format!(
            "guard_enabled: {} -> {}",
            current_settings.guard_enabled, next_settings.guard_enabled
        ));
    }
    if next_settings.guard_interval_secs != current_settings.guard_interval_secs {
        changes_summary.push(format!(
            "guard_interval_secs: {} -> {}",
            current_settings.guard_interval_secs, next_settings.guard_interval_secs
        ));
    }

    let confirmed = input.confirmed.unwrap_or(false);
    let impact_warning = high_impact_warning(&high_impact_reasons);
    let is_high_impact = impact_warning.is_some();

    if (is_high_impact && !confirmed) || changes_summary.is_empty() {
        let pac_script_redacted = backend.redact_log_text(&current_settings.pac_script);
        let settings_summary =
            summarize_system_proxy_settings(&current_settings, pac_script_redacted);
        let persisted_enabled = backend.settings.system_proxy_enabled();
        let services = backend.system_proxy.managed_services().to_vec();
        let recovery_path = backend.config.recovery_path.clone();
        let helper_socket = backend.config.helper_socket.clone();
        let log_tx = backend.proxy_log_tx.clone();
        let needs_confirmation = is_high_impact && !confirmed;
        thread::spawn(move || {
            let state = match isolated_platform_system_proxy(
                &recovery_path,
                &helper_socket,
                log_tx,
                services,
            ) {
                Ok(mut proxy) => probe_system_proxy_state(&mut proxy, persisted_enabled),
                Err(_) => McpSystemProxyStateSummary {
                    enabled: persisted_enabled,
                    recovery_pending: false,
                    services: Vec::new(),
                },
            };
            let current = McpSystemProxyOutput {
                settings: settings_summary,
                state,
            };
            let output = if needs_confirmation {
                McpUpdateSystemProxyOutput {
                    applied: false,
                    needs_confirmation: true,
                    risk: "high".into(),
                    impact_warning,
                    changes_summary,
                    current,
                    snapshot_id: None,
                    summary: "High-impact system proxy change requires user confirmation".into(),
                }
            } else {
                McpUpdateSystemProxyOutput {
                    applied: true,
                    needs_confirmation: false,
                    risk: "low".into(),
                    impact_warning: None,
                    changes_summary,
                    current,
                    snapshot_id: None,
                    summary: "No system proxy settings changed".into(),
                }
            };
            let _ = reply.send(Ok(output));
        });
        return;
    }

    if backend.proxy_job_running {
        let _ = reply.send(Err(AppError::new(
            ErrorCode::Conflict,
            "System proxy is already switching",
        )));
        return;
    }
    if backend.optimization.verifying() {
        let _ = reply.send(Err(crate::optimization::error("optimization.verifying")));
        return;
    }
    let settings_changed = next_settings != current_settings;
    let enabled_changed = next_enabled != current_enabled;
    let needs_port = (enabled_changed && next_enabled)
        || (!enabled_changed && settings_changed && backend.proxy_session.target.is_some());
    let mixed_port = if needs_port {
        match resolve_active_mixed_port(backend, &next_settings) {
            Ok(port) => Some(port),
            Err(err) => {
                let _ = reply.send(Err(err));
                return;
            }
        }
    } else {
        None
    };

    let mut session = std::mem::take(&mut backend.proxy_session);
    let mut settings_store = backend.settings.clone();
    backend.proxy_job_running = true;
    backend.optimization.invalidate();

    let explicit_services = backend.explicit_services;
    let mut managed_services = backend.system_proxy.managed_services().to_vec();
    let recovery_path = backend.config.recovery_path.clone();
    let helper_socket = backend.config.helper_socket.clone();
    let log_tx = backend.proxy_log_tx.clone();
    let data_dir = backend.config.data_dir.clone();
    let mcp_state = backend.mcp.shared_state();
    let commit_tx = event_tx.clone();

    thread::spawn(move || {
        let mut refreshed_services = None;
        let result = (|| -> Result<McpSystemProxyStateSummary, AppError> {
            mcp_state.revalidate_write(&auth)?;
            if !explicit_services && next_enabled && !current_enabled {
                let mut probe = crate::platform::MacSystemProxy::system_with_helper(
                    &recovery_path,
                    &helper_socket,
                );
                if let Ok(active) = probe.active_network_services()
                    && !active.is_empty()
                {
                    managed_services = active.clone();
                    refreshed_services = Some(active);
                }
            }
            let mut proxy = isolated_platform_system_proxy(
                &recovery_path,
                &helper_socket,
                log_tx,
                managed_services,
            )?;
            mcp_state.revalidate_write(&auth)?;
            apply_system_proxy_worker(
                &mut proxy,
                &mut settings_store,
                &mut session,
                &data_dir,
                &next_settings,
                next_enabled,
                mixed_port,
            )?;
            Ok(probe_system_proxy_state(
                &mut proxy,
                settings_store.system_proxy_enabled(),
            ))
        })();
        session.last_guard = Some(Instant::now());
        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
            DaemonMcpCommit::FinishSystemProxy {
                auth,
                settings: settings_store,
                session,
                refreshed_services,
                previous_settings: current_settings,
                previous_enabled: current_enabled,
                is_high_impact,
                changes_summary,
                result,
                reply,
            },
        )));
    });
}

fn domain_scene_to_mcp(rule: &NetworkSceneRule) -> McpNetworkScene {
    let matcher = match &rule.matcher {
        NetworkSceneMatch::SsidExact { value } => McpNetworkSceneMatcher::SsidExact {
            value: value.clone(),
        },
        NetworkSceneMatch::SsidPrefix { value } => McpNetworkSceneMatcher::SsidPrefix {
            value: value.clone(),
        },
        NetworkSceneMatch::ServiceName { value } => McpNetworkSceneMatcher::ServiceName {
            value: value.clone(),
        },
    };
    McpNetworkScene {
        id: rule.id.clone(),
        name: rule.name.clone(),
        enabled: rule.enabled,
        matcher,
        action: McpNetworkSceneAction {
            mode: rule.action.mode.map(format_run_mode),
            select_group: rule.action.select_group.clone(),
            select_node: rule.action.select_node.clone(),
            system_proxy: rule.action.system_proxy,
        },
    }
}

fn mcp_scene_to_domain(scene: McpNetworkScene) -> Result<NetworkSceneRule, AppError> {
    let matcher = match scene.matcher {
        McpNetworkSceneMatcher::SsidExact { value } => NetworkSceneMatch::SsidExact { value },
        McpNetworkSceneMatcher::SsidPrefix { value } => NetworkSceneMatch::SsidPrefix { value },
        McpNetworkSceneMatcher::ServiceName { value } => NetworkSceneMatch::ServiceName { value },
    };
    let mode = match scene.action.mode {
        Some(raw) => Some(crate::cli::ops::parse_run_mode(&raw)?),
        None => None,
    };
    let rule = NetworkSceneRule {
        id: scene.id,
        name: scene.name,
        enabled: scene.enabled,
        matcher,
        action: NetworkSceneAction {
            mode,
            select_group: scene.action.select_group,
            select_node: scene.action.select_node,
            system_proxy: scene.action.system_proxy,
        },
    };
    rule.validate()?;
    Ok(rule)
}

fn build_automation_output(backend: &Backend) -> McpAutomationOutput {
    let opt = backend.optimization.snapshot();
    let scene_status = backend.scene_engine.status();
    let network_scenes = backend
        .settings
        .get()
        .network_scenes
        .iter()
        .map(domain_scene_to_mcp)
        .collect();
    McpAutomationOutput {
        observe_enabled: opt.observe,
        active_probes_enabled: opt.active_probes,
        failover_policy: McpFailoverPolicy {
            enabled: opt.failover_policy.enabled,
            target_groups: opt.failover_policy.target_groups,
            failure_threshold: opt.failover_policy.failure_threshold,
            cooldown_secs: opt.failover_policy.cooldown_secs,
        },
        recent_failover_events: opt
            .failover_history
            .into_iter()
            .map(|event| McpFailoverEventSummary {
                id: event.id,
                timestamp: event.timestamp,
                group: event.group,
                from_node: event.previous,
                to_node: event.selected,
                reason: event.reason,
            })
            .collect(),
        network_scenes,
        network_scene_status: McpNetworkSceneStatus {
            primary_service: scene_status.context.primary_service,
            primary_interface: scene_status.context.primary_interface,
            wifi_ssid: scene_status.context.wifi_ssid,
            matched_scene_id: scene_status.matched_rule_id,
            matched_scene_name: scene_status.matched_rule_name,
            last_applied_at: scene_status.last_applied_at,
            last_error: scene_status.last_error,
        },
    }
}

fn apply_automation_transactional(
    backend: &mut Backend,
    target_observe: bool,
    target_active_probes: bool,
    target_policy: &crate::optimization::FailoverPolicy,
    target_scenes: &[NetworkSceneRule],
) -> Result<(), AppError> {
    target_policy.validate()?;
    validate_network_scenes(target_scenes)?;
    let before_opt = backend.optimization.snapshot();
    let was_busy = before_opt.busy();
    let before_observe = before_opt.observe;
    let before_probes = before_opt.active_probes;
    let before_policy = before_opt.failover_policy;
    let before_scenes = backend.settings.get().network_scenes.clone();

    let observe_changed = target_observe != before_observe;
    let probes_changed = target_active_probes != before_probes;
    let policy_changed = target_policy != &before_policy;
    let scenes_changed = target_scenes != before_scenes.as_slice();

    if (observe_changed || probes_changed || policy_changed) && was_busy {
        return Err(crate::optimization::error("optimization.busy"));
    }

    let mut applied_observe = false;
    let mut applied_probes = false;
    let mut applied_policy = false;

    let res: Result<(), AppError> = (|| {
        if observe_changed {
            let ctx = backend.optimization_context();
            backend.optimization.handle(
                crate::optimization::Command::Configure {
                    observe: target_observe,
                },
                ctx,
            )?;
            applied_observe = true;
        }
        if probes_changed {
            let ctx = backend.optimization_context();
            backend.optimization.handle(
                crate::optimization::Command::SetActiveProbes {
                    enabled: target_active_probes,
                },
                ctx,
            )?;
            applied_probes = true;
        }
        if policy_changed {
            let ctx = backend.optimization_context();
            backend.optimization.handle(
                crate::optimization::Command::ConfigureFailover {
                    policy: target_policy.clone(),
                },
                ctx,
            )?;
            applied_policy = true;
        }
        if scenes_changed {
            let mut next_settings = backend.settings.get().clone();
            next_settings.network_scenes = target_scenes.to_vec();
            backend.settings.update(next_settings)?;
        }
        Ok(())
    })();

    if let Err(err) = res {
        if applied_policy {
            let ctx = backend.optimization_context();
            let _ = backend.optimization.handle(
                crate::optimization::Command::ConfigureFailover {
                    policy: before_policy,
                },
                ctx,
            );
        }
        if applied_probes {
            let ctx = backend.optimization_context();
            let _ = backend.optimization.handle(
                crate::optimization::Command::SetActiveProbes {
                    enabled: before_probes,
                },
                ctx,
            );
        }
        if applied_observe {
            let ctx = backend.optimization_context();
            let _ = backend.optimization.handle(
                crate::optimization::Command::Configure {
                    observe: before_observe,
                },
                ctx,
            );
        }
        return Err(err);
    }
    Ok(())
}

fn handle_update_automation(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpUpdateAutomationInput,
) -> Result<McpUpdateAutomationOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let any_field = input.observe_enabled.is_some()
        || input.active_probes_enabled.is_some()
        || input.failover_policy.is_some()
        || input.network_scenes.is_some()
        || input.upsert_scene.is_some()
        || input.delete_scene_id.is_some();
    if !any_field {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one automation field to update",
        ));
    }
    if input.network_scenes.is_some()
        && (input.upsert_scene.is_some() || input.delete_scene_id.is_some())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot combine 'network_scenes' with 'upsert_scene' or 'delete_scene_id'",
        ));
    }
    if let (Some(upsert), Some(delete_id)) = (&input.upsert_scene, &input.delete_scene_id)
        && upsert.id == delete_id.trim()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot upsert and delete the same network scene id in one call",
        ));
    }

    let before_opt = backend.optimization.snapshot();
    let before_observe = before_opt.observe;
    let before_probes = before_opt.active_probes;
    let before_policy = before_opt.failover_policy;
    let before_scenes = backend.settings.get().network_scenes.clone();

    let next_observe = input.observe_enabled.unwrap_or(before_observe);
    let next_probes = input.active_probes_enabled.unwrap_or(before_probes);
    let mut next_policy = before_policy.clone();
    if let Some(patch) = input.failover_policy {
        if let Some(enabled) = patch.enabled {
            next_policy.enabled = enabled;
        }
        if let Some(target_groups) = patch.target_groups {
            next_policy.target_groups = target_groups;
        }
        if let Some(failure_threshold) = patch.failure_threshold {
            next_policy.failure_threshold = failure_threshold;
        }
        if let Some(cooldown_secs) = patch.cooldown_secs {
            next_policy.cooldown_secs = cooldown_secs;
        }
    }
    next_policy.validate()?;

    let next_scenes = match input.network_scenes {
        Some(scenes) => scenes
            .into_iter()
            .map(mcp_scene_to_domain)
            .collect::<Result<Vec<_>, _>>()?,
        None => {
            let mut scenes = before_scenes.clone();
            if let Some(delete_id) = input.delete_scene_id {
                let trimmed = delete_id.trim();
                if trimmed.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "delete_scene_id must be non-empty",
                    ));
                }
                let before_len = scenes.len();
                scenes.retain(|rule| rule.id != trimmed);
                if scenes.len() == before_len {
                    return Err(AppError::new(
                        ErrorCode::NotFound,
                        format!("Network scene '{trimmed}' not found"),
                    ));
                }
            }
            if let Some(upsert) = input.upsert_scene {
                let rule = mcp_scene_to_domain(upsert)?;
                if let Some(existing) = scenes.iter_mut().find(|item| item.id == rule.id) {
                    *existing = rule;
                } else {
                    scenes.push(rule);
                }
            }
            scenes
        }
    };
    validate_network_scenes(&next_scenes)?;

    let mut changes_summary = Vec::new();
    if next_observe != before_observe {
        changes_summary.push(format!(
            "observe_enabled: {} -> {}",
            before_observe, next_observe
        ));
    }
    if next_probes != before_probes {
        changes_summary.push(format!(
            "active_probes_enabled: {} -> {}",
            before_probes, next_probes
        ));
    }
    if next_policy != before_policy {
        changes_summary.push(format!(
            "failover_policy: enabled={}, groups={}, threshold={}, cooldown={}s",
            next_policy.enabled,
            next_policy.target_groups.len(),
            next_policy.failure_threshold,
            next_policy.cooldown_secs
        ));
    }
    if next_scenes != before_scenes {
        changes_summary.push(format!(
            "network_scenes: {} -> {} rule(s)",
            before_scenes.len(),
            next_scenes.len()
        ));
    }

    let before_scenes_by_id: BTreeMap<&str, &NetworkSceneRule> = before_scenes
        .iter()
        .map(|rule| (rule.id.as_str(), rule))
        .collect();
    let touches_system_proxy_scene = next_scenes.iter().any(|rule| {
        rule.action.system_proxy.is_some()
            && before_scenes_by_id.get(rule.id.as_str()) != Some(&rule)
    });
    let confirmed = input.confirmed.unwrap_or(false);
    let impact_warning = touches_system_proxy_scene.then(|| {
        "新增或修改包含 system_proxy 动作的网络场景规则会在切换网络时自动开关系统代理，可能导致当前网络连接短暂中断。请先向用户展示改动并确认后再传入 confirmed: true 重新调用。"
            .into()
    });
    if touches_system_proxy_scene && !confirmed {
        return Ok(McpUpdateAutomationOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning,
            changes_summary,
            current: build_automation_output(backend),
            snapshot_id: None,
            summary:
                "High-impact network scene change (system_proxy action) requires user confirmation"
                    .into(),
        });
    }

    if changes_summary.is_empty() {
        return Ok(McpUpdateAutomationOutput {
            applied: true,
            needs_confirmation: false,
            risk: "low".into(),
            impact_warning: None,
            changes_summary,
            current: build_automation_output(backend),
            snapshot_id: None,
            summary: "No automation settings changed".into(),
        });
    }

    backend.mcp.shared_state().revalidate_write(auth)?;
    apply_automation_transactional(
        backend,
        next_observe,
        next_probes,
        &next_policy,
        &next_scenes,
    )?;

    let after_fingerprint = compute_automation_fingerprint(backend)?;
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "automation",
        "automation",
        format!("Updated automation ({})", changes_summary.join(", ")),
        after_fingerprint,
        McpUndoPayload::Automation {
            previous_observe: before_observe,
            previous_active_probes: before_probes,
            previous_failover_policy: before_policy,
            previous_network_scenes: before_scenes,
        },
    );
    tray_state.invalidate();
    Ok(McpUpdateAutomationOutput {
        applied: true,
        needs_confirmation: false,
        risk: if touches_system_proxy_scene {
            "high"
        } else {
            "low"
        }
        .into(),
        impact_warning: touches_system_proxy_scene.then(|| {
            "已应用包含系统代理切换动作的网络场景变更；如出现异常可调用 verge_revert_last_change 还原。"
                .into()
        }),
        summary: format!("Updated automation: {}", changes_summary.join(", ")),
        changes_summary,
        current: build_automation_output(backend),
        snapshot_id,
    })
}

fn handle_revert_failover(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    event_id: String,
) -> Result<McpRevertFailoverOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let event_meta = backend
        .optimization
        .snapshot()
        .failover_history
        .into_iter()
        .find(|e| e.id == event_id);
    let ctx = backend.optimization_context();
    backend.optimization.handle(
        crate::optimization::Command::RevertFailover {
            event_id: event_id.clone(),
        },
        ctx,
    )?;
    tray_state.invalidate();
    if backend.engine.is_some() {
        let mut proxies_resp = backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
        backend.order_proxy_groups(&mut proxies_resp);
        tray::send_response(server, proxies_resp);
    }
    let (group, restored_node) = event_meta
        .map(|e| (e.group, e.previous))
        .unwrap_or_default();
    Ok(McpRevertFailoverOutput {
        event_id: event_id.clone(),
        summary: format!("Reverted failover event '{event_id}' ({group} -> {restored_node})"),
        group,
        restored_node,
    })
}

fn handle_update_tailscale_settings(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpUpdateTailscaleSettingsInput,
) -> Result<ProfileWrite<McpUpdateTailscaleSettingsOutput>, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let any_field = input.enabled.is_some()
        || input.hostname.is_some()
        || input.route_ips.is_some()
        || input.magic_dns.is_some()
        || input.subnets.is_some()
        || input.exit_node.is_some()
        || input.clear_exit_node.is_some();
    if !any_field {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one Tailscale setting to update",
        ));
    }
    if input.clear_exit_node == Some(true)
        && input
            .exit_node
            .as_deref()
            .is_some_and(|raw| !raw.trim().is_empty())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot specify both non-empty 'exit_node' and 'clear_exit_node: true'",
        ));
    }

    let current_core = backend.profiles.network_settings()?;
    let current_ts = (*current_core.tailscale).clone();
    let mut next_ts = current_ts.clone();

    if let Some(enabled) = input.enabled {
        next_ts.enabled = enabled;
    }
    if let Some(hostname) = input.hostname {
        next_ts.hostname = hostname.trim().to_ascii_lowercase();
    }
    if let Some(route_ips) = input.route_ips {
        next_ts.route_ips = route_ips;
    }
    if let Some(magic_dns) = input.magic_dns {
        next_ts.magic_dns = magic_dns;
    }
    if let Some(subnets) = input.subnets {
        let parsed: Vec<ipnet::IpNet> = subnets
            .into_iter()
            .map(|raw| {
                raw.trim().parse::<ipnet::IpNet>().map_err(|_| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("invalid Tailscale subnet CIDR: '{raw}'"),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        next_ts.subnets = parsed;
    }
    if input.clear_exit_node == Some(true) {
        next_ts.exit_node = None;
    } else if let Some(raw_exit) = input.exit_node {
        let trimmed = raw_exit.trim();
        if trimmed.is_empty() {
            next_ts.exit_node = None;
        } else {
            let ip: std::net::Ipv4Addr = trimmed.parse().map_err(|_| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("invalid Tailscale exit_node IPv4 address: '{trimmed}'"),
                )
            })?;
            next_ts.exit_node = Some(ip);
        }
    }

    let mut next_core = current_core.clone();
    *next_core.tailscale = next_ts.clone();
    next_ts.validate()?;
    next_core.validate()?;

    let mut changes_summary = Vec::new();
    let mut high_impact_reasons = Vec::new();

    if next_ts.enabled != current_ts.enabled {
        changes_summary.push(format!(
            "enabled: {} -> {}",
            current_ts.enabled, next_ts.enabled
        ));
        if next_ts.enabled {
            high_impact_reasons.push(
                "开启 Tailscale 会重建代理出站并可能短暂影响连接；首次登录 Tailscale 仍需用户在 Verge 设置页通过浏览器完成认证",
            );
        } else {
            high_impact_reasons.push("关闭 Tailscale 会断开所有经由 Tailnet 的代理连接");
        }
    }
    if next_ts.hostname != current_ts.hostname {
        changes_summary.push(format!(
            "hostname: {} -> {}",
            current_ts.hostname, next_ts.hostname
        ));
    }
    if next_ts.route_ips != current_ts.route_ips {
        changes_summary.push(format!(
            "route_ips: {} -> {}",
            current_ts.route_ips, next_ts.route_ips
        ));
    }
    if next_ts.magic_dns != current_ts.magic_dns {
        changes_summary.push(format!(
            "magic_dns: {} -> {}",
            current_ts.magic_dns, next_ts.magic_dns
        ));
    }
    if next_ts.subnets != current_ts.subnets {
        changes_summary.push(format!(
            "subnets: {} -> {} route(s)",
            current_ts.subnets.len(),
            next_ts.subnets.len()
        ));
    }
    if next_ts.exit_node != current_ts.exit_node {
        changes_summary.push(format!(
            "exit_node: {:?} -> {:?}",
            current_ts.exit_node.map(|ip| ip.to_string()),
            next_ts.exit_node.map(|ip| ip.to_string())
        ));
        high_impact_reasons
            .push("修改 Tailscale 出口节点 exit_node 会影响全流量出口并可能导致现有连接中断");
    }

    let confirmed = input.confirmed.unwrap_or(false);
    let impact_warning = high_impact_warning(&high_impact_reasons);
    let is_high_impact = impact_warning.is_some();

    if is_high_impact && !confirmed {
        return Ok(ProfileWrite::Immediate(McpUpdateTailscaleSettingsOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning,
            changes_summary,
            settings: tailscale_settings_summary(&current_ts),
            snapshot_id: None,
            summary: "High-impact Tailscale change requires user confirmation".into(),
        }));
    }

    if changes_summary.is_empty() {
        return Ok(ProfileWrite::Immediate(McpUpdateTailscaleSettingsOutput {
            applied: true,
            needs_confirmation: false,
            risk: "low".into(),
            impact_warning: None,
            changes_summary,
            settings: tailscale_settings_summary(&current_ts),
            snapshot_id: None,
            summary: "No Tailscale settings changed".into(),
        }));
    }

    backend.mcp.shared_state().revalidate_write(auth)?;
    let finish = move |backend: &mut Backend| {
        let after_fingerprint = compute_tailscale_settings_fingerprint(backend)?;
        let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
            "tailscale_settings",
            "tailscale",
            format!(
                "Updated Tailscale settings ({})",
                changes_summary.join(", ")
            ),
            after_fingerprint,
            McpUndoPayload::TailscaleSettings {
                previous_tailscale: current_ts,
            },
        );
        let saved_ts = backend
            .profiles
            .network_settings()
            .map(|net| *net.tailscale)
            .unwrap_or(next_ts);
        Ok(McpUpdateTailscaleSettingsOutput {
        applied: true,
        needs_confirmation: false,
        risk: if is_high_impact { "high" } else { "low" }.into(),
        impact_warning: is_high_impact.then(|| {
            "已应用 Tailscale 高风险变更；如出现连通性问题可调用 verge_revert_last_change 还原。"
                .into()
        }),
        summary: format!("Updated Tailscale settings: {}", changes_summary.join(", ")),
        changes_summary,
        settings: tailscale_settings_summary(&saved_ts),
        snapshot_id,
    })
    };
    if super::rule_job::recovering_port(backend) {
        return Ok(ProfileWrite::Apply(
            Box::new(AppCommand::UpdateCoreNetworkSettings {
                settings: next_core,
            }),
            Box::new(move |backend, _| finish(backend)),
        ));
    }
    backend.update_core_network(next_core)?;
    tray_state.invalidate();
    finish(backend).map(ProfileWrite::Immediate)
}

fn format_theme(theme: ThemePreference) -> String {
    match theme {
        ThemePreference::System => "system".into(),
        ThemePreference::Light => "light".into(),
        ThemePreference::Dark => "dark".into(),
    }
}

fn parse_theme(raw: &str) -> Result<ThemePreference, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "system" => Ok(ThemePreference::System),
        "light" => Ok(ThemePreference::Light),
        "dark" => Ok(ThemePreference::Dark),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unsupported theme '{other}'; expected 'system', 'light', or 'dark'"),
        )),
    }
}

fn build_app_settings_output(
    snapshot: crate::domain::ApplicationSettingsSnapshot,
    helper_status: McpHelperStatus,
    external_controller: McpExternalControllerSummary,
    desktop_capabilities: Option<McpDesktopCapabilities>,
    global_hotkey_status: Option<McpGlobalHotkeyStatus>,
) -> McpAppSettingsOutput {
    McpAppSettingsOutput {
        theme: format_theme(snapshot.settings.theme),
        accent_color: snapshot.settings.accent_color.map(|c| c.to_hex()),
        language: snapshot.settings.language,
        log_limit: snapshot.settings.log_limit,
        update_channel: format_update_channel(snapshot.settings.update_channel).to_owned(),
        auto_update_checks: McpAutomaticChecks {
            app: snapshot.settings.auto_update_checks.app,
            mihomo: snapshot.settings.auto_update_checks.mihomo,
            tap: snapshot.settings.auto_update_checks.tap,
        },
        launch_at_login: snapshot.settings.launch_at_login,
        global_hotkey: snapshot.settings.global_hotkey,
        tailremote_targets: snapshot
            .settings
            .tailremote_targets
            .into_iter()
            .map(|target| McpTailRemoteTarget {
                id: target.id,
                name: target.name,
                address: target.address,
            })
            .collect(),
        app_version: snapshot.app_version,
        data_directory: snapshot.data_directory,
        helper_status,
        external_controller,
        desktop_capabilities,
        global_hotkey_status,
    }
}

fn handle_update_app_settings(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpUpdateAppSettingsInput,
) -> Result<McpUpdateAppSettingsOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let any_field = input.theme.is_some()
        || input.accent_color.is_some()
        || input.clear_accent_color.is_some()
        || input.language.is_some()
        || input.log_limit.is_some()
        || input.update_channel.is_some()
        || input.auto_update_checks.is_some()
        || input.global_hotkey.is_some()
        || input.clear_global_hotkey.is_some()
        || input.tailremote_targets.is_some();
    if !any_field {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify at least one app setting to update",
        ));
    }
    if input.clear_accent_color == Some(true)
        && input
            .accent_color
            .as_deref()
            .is_some_and(|raw| !raw.trim().is_empty())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot specify both non-empty 'accent_color' and 'clear_accent_color: true'",
        ));
    }
    if input.clear_global_hotkey == Some(true)
        && input
            .global_hotkey
            .as_deref()
            .is_some_and(|raw| !raw.trim().is_empty())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cannot specify both non-empty 'global_hotkey' and 'clear_global_hotkey: true'",
        ));
    }

    let previous = backend.settings.get().clone();
    let mut next = previous.clone();

    if let Some(theme) = input.theme {
        next.theme = parse_theme(&theme)?;
    }
    if input.clear_accent_color == Some(true) {
        next.accent_color = None;
    } else if let Some(raw_accent) = input.accent_color {
        let trimmed = raw_accent.trim();
        if trimmed.is_empty() {
            next.accent_color = None;
        } else {
            next.accent_color = Some(crate::domain::AccentColor::parse(trimmed)?);
        }
    }
    if let Some(language) = input.language {
        next.language = language.trim().to_owned();
    }
    if let Some(log_limit) = input.log_limit {
        next.log_limit = log_limit;
    }
    if let Some(channel) = input.update_channel {
        next.update_channel = parse_update_channel(&channel)?;
    }
    if let Some(checks) = input.auto_update_checks {
        if let Some(app) = checks.app {
            next.auto_update_checks.app = app;
        }
        if let Some(mihomo) = checks.mihomo {
            next.auto_update_checks.mihomo = mihomo;
        }
        if let Some(tap) = checks.tap {
            next.auto_update_checks.tap = tap;
        }
    }
    if input.clear_global_hotkey == Some(true) {
        next.global_hotkey = None;
    } else if let Some(raw_hotkey) = input.global_hotkey {
        let trimmed = raw_hotkey.trim();
        if trimmed.is_empty() {
            next.global_hotkey = None;
        } else {
            if backend.config.channel.is_dev() {
                return Err(crate::identity::dev_restriction());
            }
            next.global_hotkey = Some(GlobalHotkeySpec::parse(trimmed)?.normalized());
        }
    }
    if let Some(targets) = input.tailremote_targets {
        let normalized: Vec<TailRemoteTarget> = targets
            .into_iter()
            .map(|target| {
                let address = tailremote_url(&target.address)
                    .map_err(|key| AppError::new(ErrorCode::ValidationFailed, key))?;
                Ok(TailRemoteTarget {
                    id: target.id.trim().to_owned(),
                    name: target.name.trim().to_owned(),
                    address,
                })
            })
            .collect::<Result<_, AppError>>()?;
        next.tailremote_targets = normalized;
    }
    next.validate()?;

    let mut changes_summary = Vec::new();
    if next.theme != previous.theme {
        changes_summary.push(format!(
            "theme: {} -> {}",
            format_theme(previous.theme),
            format_theme(next.theme)
        ));
    }
    if next.accent_color != previous.accent_color {
        changes_summary.push(format!(
            "accent_color: {:?} -> {:?}",
            previous.accent_color.map(|c| c.to_hex()),
            next.accent_color.map(|c| c.to_hex())
        ));
    }
    if next.language != previous.language {
        changes_summary.push(format!(
            "language: {} -> {}",
            previous.language, next.language
        ));
    }
    if next.log_limit != previous.log_limit {
        changes_summary.push(format!(
            "log_limit: {} -> {}",
            previous.log_limit, next.log_limit
        ));
    }
    if next.update_channel != previous.update_channel {
        changes_summary.push(format!(
            "update_channel: {} -> {}",
            format_update_channel(previous.update_channel),
            format_update_channel(next.update_channel)
        ));
    }
    if next.auto_update_checks != previous.auto_update_checks {
        changes_summary.push(format!(
            "auto_update_checks: app={}, mihomo={}, tap={}",
            next.auto_update_checks.app,
            next.auto_update_checks.mihomo,
            next.auto_update_checks.tap
        ));
    }
    if next.global_hotkey != previous.global_hotkey {
        changes_summary.push(format!(
            "global_hotkey: {:?} -> {:?}",
            previous.global_hotkey, next.global_hotkey
        ));
    }
    if next.tailremote_targets != previous.tailremote_targets {
        changes_summary.push(format!(
            "tailremote_targets: {} -> {} target(s)",
            previous.tailremote_targets.len(),
            next.tailremote_targets.len()
        ));
    }

    let build_current = |backend: &mut Backend| {
        let snapshot = backend.settings_snapshot();
        let core_network = backend.profiles.network_settings().ok();
        let external_controller = external_controller_summary(core_network.as_ref());
        let desktop_capabilities = Some(format_desktop_capabilities(backend));
        let global_hotkey_status = Some(format_global_hotkey_status(backend));
        let sensitive = backend.sensitive_values();
        let helper_status = format_helper_status(
            super::tun::helper_status_for_config(&backend.config),
            &backend.config.secret,
            &sensitive,
        );
        build_app_settings_output(
            snapshot,
            helper_status,
            external_controller,
            desktop_capabilities,
            global_hotkey_status,
        )
    };

    if changes_summary.is_empty() {
        return Ok(McpUpdateAppSettingsOutput {
            applied: true,
            changes_summary,
            current: build_current(backend),
            snapshot_id: None,
            summary: "No application settings changed".into(),
        });
    }

    backend.mcp.shared_state().revalidate_write(auth)?;
    backend.settings.update(next.clone())?;
    if next.global_hotkey != previous.global_hotkey {
        backend.queue_hotkey_sync(next.global_hotkey.as_deref());
    }
    let after_fingerprint = compute_app_settings_fingerprint(backend)?;
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "app_settings",
        "app_settings",
        format!("Updated app settings ({})", changes_summary.join(", ")),
        after_fingerprint,
        McpUndoPayload::AppSettings {
            previous_theme: previous.theme,
            previous_accent_color: previous.accent_color,
            previous_language: previous.language,
            previous_log_limit: previous.log_limit,
            previous_update_channel: previous.update_channel,
            previous_auto_update_checks: previous.auto_update_checks,
            previous_global_hotkey: previous.global_hotkey,
            previous_tailremote_targets: previous.tailremote_targets,
        },
    );
    tray_state.invalidate();
    broadcast_app_settings(backend, server, "Application settings updated via MCP");
    Ok(McpUpdateAppSettingsOutput {
        applied: true,
        summary: format!("Updated app settings: {}", changes_summary.join(", ")),
        changes_summary,
        current: build_current(backend),
        snapshot_id,
    })
}

fn parse_geodata_kind(raw: &str) -> Result<(GeoDataKind, &'static str), AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "geoip" => Ok((GeoDataKind::GeoIp, "geoip")),
        "geosite" => Ok((GeoDataKind::GeoSite, "geosite")),
        "country" => Ok((GeoDataKind::Country, "country")),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported GeoData kind '{other}'; expected 'geoip', 'geosite', or 'country'"
            ),
        )),
    }
}

fn redact_connection_field(value: &str, secret: &str, sensitive_refs: &[&str]) -> String {
    let redacted =
        crate::application::redact_sensitive_text(value, secret, sensitive_refs).into_owned();
    if !redacted.contains("://") && (redacted.contains('?') || redacted.contains('@')) {
        let synthetic = format!("https://{redacted}");
        if let std::borrow::Cow::Owned(cleaned) =
            crate::application::redact_sensitive_text(&synthetic, secret, sensitive_refs)
        {
            return cleaned
                .strip_prefix("https://")
                .unwrap_or(&cleaned)
                .to_owned();
        }
    }
    redacted
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_mcp_connections_output(
    snapshot: crate::domain::ConnectionSnapshot,
    closed_snapshot: Vec<crate::domain::ClosedConnectionEntry>,
    host: Option<String>,
    chain: Option<String>,
    limit: usize,
    include_closed: bool,
    secret: &str,
    sensitive_values: &[String],
) -> McpConnectionsOutput {
    let sensitive_refs = sensitive_refs(sensitive_values);
    let host_q = host
        .as_deref()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    let chain_q = chain
        .as_deref()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty());
    let total_connections = snapshot.connection_count.max(snapshot.connections.len());
    let mut closed = include_closed.then_some(closed_snapshot);
    if let Some(rows) = &mut closed
        && !rows.is_empty()
    {
        let active_ids: std::collections::HashSet<&str> = snapshot
            .connections
            .iter()
            .map(|conn| conn.id.as_str())
            .collect();
        rows.retain(|row| !active_ids.contains(row.connection.id.as_str()));
    }
    let to_entry = |conn: crate::domain::Connection, closed: bool| McpConnectionEntry {
        id: conn.id,
        network: conn.network,
        host: redact_connection_field(&conn.host, secret, &sensitive_refs),
        destination: redact_connection_field(&conn.destination, secret, &sensitive_refs),
        upload: conn.upload,
        download: conn.download,
        start: conn.start,
        rule: redact_connection_field(&conn.rule, secret, &sensitive_refs),
        rule_payload: redact_connection_field(&conn.rule_payload, secret, &sensitive_refs),
        chains: conn
            .chains
            .iter()
            .map(|item| redact_connection_field(item, secret, &sensitive_refs))
            .collect(),
        closed,
    };
    let matches_filters = |entry: &McpConnectionEntry| {
        if let Some(ref query) = host_q {
            let ok = entry.host.to_ascii_lowercase().contains(query)
                || entry.destination.to_ascii_lowercase().contains(query);
            if !ok {
                return false;
            }
        }
        if let Some(ref query) = chain_q {
            let ok = entry
                .chains
                .iter()
                .any(|item| item.to_ascii_lowercase().contains(query));
            if !ok {
                return false;
            }
        }
        true
    };
    let mut active = snapshot.connections;
    let mut matched_connections = 0;
    let filtered = host_q.is_some() || chain_q.is_some();
    if !filtered {
        matched_connections = active.len() + closed.as_ref().map_or(0, Vec::len);
        active.truncate(limit);
        if let Some(rows) = &mut closed {
            rows.truncate(limit - active.len());
        }
    }
    let mut remaining = limit;
    let mut select = |conn, closed| {
        let entry = to_entry(conn, closed);
        // Filters must see only redacted fields, even when counting beyond the page.
        if filtered {
            if !matches_filters(&entry) {
                return None;
            }
            matched_connections += 1;
        }
        if remaining == 0 {
            return None;
        }
        remaining -= 1;
        Some(entry)
    };
    let connections = active
        .into_iter()
        .filter_map(|conn| select(conn, false))
        .collect();
    let closed_connections = closed.map(|rows| {
        rows.into_iter()
            .filter_map(|row| select(row.connection, true))
            .collect()
    });
    McpConnectionsOutput {
        upload_total: snapshot.upload_total,
        download_total: snapshot.download_total,
        total_connections,
        matched_connections,
        connections,
        closed_connections,
    }
}

// New cores sanitize before pagination. Keep the existing flat MCP schema so
// clients can use the same body and event fields across sidecar upgrades.
fn inspect_tap_flow(
    client: &crate::tap::client::TapClient,
    args: &crate::mcp::backend::TapInspectFlowArgs,
) -> Result<McpTapInspectFlowOutput, AppError> {
    let id = args.id;
    if client.status()?.diagnostics {
        let mut wire: serde_json::Value = client.inspect_flow(args)?;
        let invalid =
            || AppError::new(ErrorCode::CoreUnavailable, "Invalid MitM inspection result");
        let mut data = wire["flow"].take();
        if data["id"].as_i64() != Some(id) {
            return Err(invalid());
        }
        data["available"] = wire["available"].take();
        data["upstream_protocol"] = wire["upstream_protocol"].take();
        data["error"] = wire["error"].take();
        for (selected, key, field, dest) in [
            (args.include_path, "path", "value", "path"),
            (args.include_query, "query", "value", "query"),
            (
                args.include_request_headers,
                "request_headers",
                "headers",
                "request_headers",
            ),
            (
                args.include_response_headers,
                "response_headers",
                "headers",
                "response_headers",
            ),
            (
                args.include_request_body,
                "request_body",
                "",
                "request_body",
            ),
            (
                args.include_response_body,
                "response_body",
                "",
                "response_body",
            ),
            (args.include_sse, "sse", "events", "sse_events"),
            (args.include_ws, "ws", "frames", "ws_frames"),
        ] {
            if !selected {
                continue;
            }
            let mut section = wire[key].take();
            if matches!(key, "request_headers" | "response_headers")
                && let Some(trailers) = section.get_mut("trailers")
            {
                data[if key == "request_headers" {
                    "request_trailers"
                } else {
                    "response_trailers"
                }] = trailers.take();
            }
            let status: crate::mcp::backend::TapSectionStatus =
                serde_json::from_value(section.clone()).map_err(|_| invalid())?;
            data["sections"][key] = serde_json::to_value(status).map_err(|_| invalid())?;
            if field.is_empty() {
                data[dest] = section;
            } else if let Some(value) = section.get_mut(field) {
                data[dest] = value.take();
            }
        }
        return serde_json::from_value(data).map_err(|_| invalid());
    }
    if args.request_body_offset != 0
        || args.response_body_offset != 0
        || args.ws_after_seq != 0
        || args.sse_offset != 0
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            TAP_PAGINATION_REQUIRES_UPDATE_MSG,
        ));
    }
    let detail = client.get_flow(id)?;
    if detail.summary.id != id {
        return Err(AppError::new(ErrorCode::CoreUnavailable, "Mismatched flow"));
    }
    let body = |enabled: bool, side: &str, size: i64| -> Result<_, AppError> {
        if !enabled || size == 0 {
            return Ok(None);
        }
        let chunk = client.get_body(id, side, 0, 65536, true)?;
        if chunk.decode_error.is_some() {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                "MitM body could not be decoded",
            ));
        }
        Ok(Some(chunk))
    };
    let request = body(
        args.include_request_body,
        "request",
        detail.request_body.captured_size,
    )?;
    let response = body(
        args.include_response_body,
        "response",
        detail.response_body.captured_size,
    )?;
    let frames = if args.include_ws && detail.summary.is_websocket {
        Some(client.get_ws_frames(id, 0, 50)?.frames)
    } else {
        None
    };
    let mut out = sanitize_tap_flow_inspection(
        &detail,
        request.as_ref(),
        response.as_ref(),
        frames.as_deref(),
        args.max_body_bytes,
        args.include_sse,
        args.include_ws,
    );
    if let Some((path, query)) = out.path.split_once('?') {
        if args.include_query {
            out.query = Some(query.to_owned());
        }
        out.path = path.to_owned();
    }
    out.url.clear();
    out.error = out.error.map(|_| "request failed".into());
    if !args.include_path {
        out.path.clear();
    }
    if !args.include_request_headers {
        out.request_headers.clear();
        out.request_trailers.clear();
    }
    if !args.include_response_headers {
        out.response_headers.clear();
        out.response_trailers.clear();
    }
    if args.max_events > 0 {
        out.diagnostics.sse_truncated |= out.sse_events.len() > args.max_events;
        out.sse_events.truncate(args.max_events);
    }
    if args.max_frames > 0 {
        out.diagnostics.ws_truncated |= out.ws_frames.len() > args.max_frames;
        out.ws_frames.truncate(args.max_frames);
    }
    Ok(out)
}

async fn wait_tap_events(
    addr: &str,
    token: &str,
    args: &crate::mcp::backend::TapWaitArgs,
) -> Result<crate::mcp::backend::TapWaitOutput, AppError> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(17))
        .build()
        .map_err(|_| tap_not_running_error())?;
    let body = serde_json::to_vec(args)
        .map_err(|_| AppError::new(ErrorCode::InvalidInput, "invalid wait parameters"))?;
    let response = client
        .post(format!("http://{addr}/api/wait"))
        .header("X-Tap-Token", token)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| tap_not_running_error())?;
    match response.status().as_u16() {
        200 => {}
        400 => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "invalid wait parameters",
            ));
        }
        409 => {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "too many concurrent waits",
            ));
        }
        401 | 403 => {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "MitM sidecar authorization failed",
            ));
        }
        404 => {
            // Older cores have no wait endpoint. Distinguish them from an expired flow.
            let status = client
                .get(format!("http://{addr}/api/status"))
                .header("X-Tap-Token", token)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|_| tap_not_running_error())?
                .bytes()
                .await
                .map_err(|_| tap_not_running_error())?;
            let status: crate::tap::TapStatusResponse =
                serde_json::from_slice(&status).map_err(|_| tap_not_running_error())?;
            if !status.diagnostics {
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    TAP_WAIT_REQUIRES_UPDATE_MSG,
                ));
            }
            return Err(AppError::new(
                ErrorCode::NotFound,
                "MitM captured flow not found",
            ));
        }
        _ => {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "MitM wait failed",
            ));
        }
    }
    let data = response
        .bytes()
        .await
        .map_err(|_| tap_not_running_error())?;
    let out: crate::mcp::backend::TapWaitOutput = serde_json::from_slice(&data)
        .map_err(|_| AppError::new(ErrorCode::CoreUnavailable, "invalid MitM wait response"))?;
    if let Some(id) = args.flow_id
        && out
            .events
            .iter()
            .chain(out.flow_snapshot.iter())
            .any(|item| item.id != id)
    {
        return Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "Mismatched flow in wait response",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod diagnosis_tests;

fn parse_mcp_pipeline_step(
    raw: serde_json::Value,
) -> Result<crate::config::pipeline::PipelineStep, AppError> {
    let Some(map) = raw.as_object() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "pipeline step must be a JSON object with keys: id, name, enabled, [on-missing], op, with",
        ));
    };
    const ALLOWED_STEP_KEYS: [&str; 6] = ["id", "name", "enabled", "on-missing", "op", "with"];
    for key in map.keys() {
        if !ALLOWED_STEP_KEYS.contains(&key.as_str()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("unknown pipeline step field '{key}'"),
            ));
        }
    }
    let step: crate::config::pipeline::PipelineStep =
        serde_json::from_value(raw).map_err(|err| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid pipeline step: {err}"),
            )
        })?;
    step.op.validate()?;
    Ok(step)
}

fn scrub_json_sensitive(value: &mut serde_json::Value, secret: &str, sensitive_refs: &[&str]) {
    match value {
        serde_json::Value::String(text) => {
            *text = crate::application::redact_sensitive_text(text, secret, sensitive_refs)
                .into_owned();
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scrub_json_sensitive(item, secret, sensitive_refs);
            }
        }
        serde_json::Value::Object(map) => {
            for val in map.values_mut() {
                scrub_json_sensitive(val, secret, sensitive_refs);
            }
        }
        _ => {}
    }
}

fn redacted_pipeline_views(
    backend: &Backend,
    cfg: &crate::config::pipeline::PipelineConfig,
) -> Result<(serde_json::Value, String), AppError> {
    let sensitive = backend.sensitive_values();
    redacted_pipeline_views_with_refs(backend, cfg, &sensitive_refs(&sensitive))
}

fn redacted_pipeline_views_with_refs(
    backend: &Backend,
    cfg: &crate::config::pipeline::PipelineConfig,
    sensitive_refs: &[&str],
) -> Result<(serde_json::Value, String), AppError> {
    let mut pipeline_json = crate::config::pipeline::redact_pipeline_for_mcp(cfg);
    scrub_json_sensitive(&mut pipeline_json, &backend.config.secret, sensitive_refs);
    let redacted_cfg = crate::config::pipeline::redact_pipeline_config_for_mcp(cfg);
    let rendered = serde_yaml::to_string(&redacted_cfg)
        .map_err(|err| AppError::new(ErrorCode::StorageFailed, err.to_string()))?;
    let pipeline_yaml = crate::application::redact_sensitive_text(
        &rendered,
        &backend.config.secret,
        sensitive_refs,
    )
    .into_owned();
    Ok((pipeline_json, pipeline_yaml))
}

fn check_pipeline_expected_revision(expected: Option<&str>, actual: &str) -> Result<(), AppError> {
    if let Some(expected_rev) = expected
        && expected_rev != actual
    {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!(
                "pipeline revision mismatch (expected '{expected_rev}', current '{actual}'); call verge_pipeline_get to reload the latest revision before retrying"
            ),
        ));
    }
    Ok(())
}

fn resolve_pipeline_scope(
    backend: &Backend,
    scope: &str,
    profile_id: Option<&str>,
) -> Result<(String, Option<Profile>), AppError> {
    let normalized = scope.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "global" => {
            if profile_id.is_some_and(|s| !s.trim().is_empty()) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "profile_id must be omitted when scope is 'global'",
                ));
            }
            Ok(("global".to_owned(), None))
        }
        "profile" => {
            let profile = resolve_profile_target(backend, profile_id, None, true)?;
            Ok(("profile".to_owned(), Some(profile)))
        }
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            "scope must be 'global' or 'profile'",
        )),
    }
}

fn compute_pipeline_warnings(
    backend: &Backend,
    scope: Option<&ProfileId>,
    draft: &crate::config::pipeline::PipelineConfig,
) -> Vec<McpPipelineWarning> {
    if draft.steps.is_empty() {
        return Vec::new();
    }
    let target_profile = match scope {
        Some(profile_id) => Some(profile_id.clone()),
        None => backend.profiles.selected().cloned().or_else(|| {
            backend
                .profiles
                .list()
                .first()
                .map(|profile| profile.id.clone())
        }),
    };
    let Some(target_id) = target_profile else {
        return Vec::new();
    };
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    match backend
        .profiles
        .pipeline_warnings_for_scope_ephemeral(scope, &target_id, draft)
    {
        Ok(raw_warnings) => raw_warnings
            .into_iter()
            .map(|w| McpPipelineWarning {
                step_id: w.step_id,
                message: redact(&w.message),
            })
            .collect(),
        Err(err) => vec![McpPipelineWarning {
            step_id: String::new(),
            message: format!("warning check failed: {}", redact(&err.message)),
        }],
    }
}

fn handle_pipeline_get(
    backend: &Backend,
    scope: &str,
    profile_id: Option<&str>,
) -> Result<McpPipelineGetOutput, AppError> {
    let (scope, profile) = resolve_pipeline_scope(backend, scope, profile_id)?;
    match profile {
        None => {
            let draft = backend.profiles.global_pipeline_draft().clone();
            let revision = backend.profiles.global_pipeline_revision();
            let enabled = backend.profiles.global_merge_enabled();
            let enabled_override = backend.profiles.global_merge_enabled_override();
            let step_count = draft.steps.len();
            let (pipeline, pipeline_yaml) = redacted_pipeline_views(backend, &draft)?;
            let warnings = compute_pipeline_warnings(backend, None, &draft);
            Ok(McpPipelineGetOutput {
                scope,
                profile_id: None,
                profile_name: None,
                revision,
                enabled,
                enabled_override,
                step_count,
                pipeline,
                pipeline_yaml,
                warnings,
            })
        }
        Some(profile) => {
            let draft = backend.profiles.profile_merge_draft(&profile.id);
            let revision = backend.profiles.profile_pipeline_revision(&profile.id)?;
            let enabled = backend.profiles.profile_merge_enabled(&profile.id);
            let enabled_override = backend.profiles.profile_merge_enabled_override(&profile.id);
            let step_count = draft.steps.len();
            let (pipeline, pipeline_yaml) = redacted_pipeline_views(backend, &draft)?;
            let warnings = compute_pipeline_warnings(backend, Some(&profile.id), &draft);
            Ok(McpPipelineGetOutput {
                scope,
                profile_id: Some(profile.id.as_str().to_owned()),
                profile_name: Some(profile.name),
                revision,
                enabled,
                enabled_override,
                step_count,
                pipeline,
                pipeline_yaml,
                warnings,
            })
        }
    }
}

struct PipelineMutationMeta<'a> {
    scope: String,
    profile: Option<Profile>,
    action: &'a str,
    step_id: Option<String>,
    undo_summary: String,
}

fn validate_agent_pipeline_js_steps(
    backend: &Backend,
    profile: Option<&Profile>,
    current_draft: &crate::config::pipeline::PipelineConfig,
    next_cfg: &crate::config::pipeline::PipelineConfig,
    action: &str,
) -> Result<(), AppError> {
    let mut changed_or_added_js_ids = BTreeSet::new();
    let mut probe_only_steps = Vec::new();
    for step in &next_cfg.steps {
        if !matches!(step.op, crate::config::pipeline::PipelineOp::Js(_)) {
            continue;
        }
        let existing = current_draft.steps.iter().find(|cur| cur.id == step.id);
        let op_changed = existing.is_none_or(|cur| cur.op != step.op);
        let newly_enabled = step.enabled && existing.is_some_and(|cur| !cur.enabled);
        if op_changed {
            changed_or_added_js_ids.insert(step.id.clone());
        }
        if op_changed || newly_enabled {
            let mut enabled_step = step.clone();
            enabled_step.enabled = true;
            probe_only_steps.push(enabled_step);
        }
    }
    if probe_only_steps.is_empty() {
        return Ok(());
    }
    let redact_err = |err: AppError| AppError::new(err.code, backend.redact_log_text(&err.message));
    match profile {
        Some(target) => {
            let mut probe_cfg = next_cfg.clone();
            for step in &mut probe_cfg.steps {
                if changed_or_added_js_ids.contains(&step.id) {
                    step.enabled = true;
                }
            }
            if probe_cfg != *next_cfg {
                backend
                    .profiles
                    .validate_agent_profile_pipeline_config(&target.id, &probe_cfg, action)
                    .map_err(redact_err)?;
            }
        }
        None => {
            if backend.profiles.list().is_empty() {
                let synthetic_id = ProfileId::parse("global-validation")?;
                let before: serde_yaml::Value = serde_yaml::from_str(
                    "mode: rule\nmixed-port: 7890\nproxies: []\nproxy-groups: []\nrules:\n  - MATCH,DIRECT\n",
                )
                .map_err(|err| AppError::new(ErrorCode::StorageFailed, err.to_string()))?;
                let probe_js_cfg = crate::config::pipeline::PipelineConfig {
                    version: crate::config::pipeline::PIPELINE_SCHEMA_VERSION,
                    steps: probe_only_steps,
                };
                let scripts_root = backend.profiles.paths().profiles_dir();
                let (after, _, _) = backend
                    .profiles
                    .apply_pipeline_with_boa(
                        &synthetic_id,
                        "global-validation",
                        &before,
                        &probe_js_cfg,
                        Some(&scripts_root),
                        false,
                        None,
                    )
                    .map_err(redact_err)?;
                crate::config::pipeline::ensure_no_dangerous_inbound_keys_mutated(
                    &before,
                    &after,
                    action,
                    "global-validation",
                )
                .map_err(redact_err)?;
                crate::config::pipeline::ensure_protected_network_keys_unchanged(
                    &before,
                    &after,
                    action,
                    "global-validation",
                )
                .map_err(redact_err)?;
            } else {
                let mut probe_cfg = next_cfg.clone();
                for step in &mut probe_cfg.steps {
                    if changed_or_added_js_ids.contains(&step.id) {
                        step.enabled = true;
                    }
                }
                if probe_cfg != *next_cfg {
                    backend
                        .profiles
                        .validate_agent_global_pipeline_config(&probe_cfg, action)
                        .map_err(redact_err)?;
                }
            }
        }
    }
    Ok(())
}

fn commit_agent_pipeline_mutation(
    backend: &mut Backend,
    auth: &AuthContext,
    meta: PipelineMutationMeta<'_>,
    current_draft: &crate::config::pipeline::PipelineConfig,
    next_cfg: crate::config::pipeline::PipelineConfig,
) -> Result<McpPipelineMutationOutput, AppError> {
    let PipelineMutationMeta {
        scope,
        profile,
        action,
        step_id,
        undo_summary,
    } = meta;
    let action_label = format!("agent pipeline {action}");
    validate_agent_pipeline_js_steps(
        backend,
        profile.as_ref(),
        current_draft,
        &next_cfg,
        &action_label,
    )?;
    let next_yaml = crate::config::pipeline::serialize_pipeline_yaml(&next_cfg)?;
    match profile {
        None => {
            backend
                .profiles
                .validate_agent_global_pipeline_config(&next_cfg, &action_label)
                .map_err(|err| AppError::new(err.code, backend.redact_log_text(&err.message)))?;
            backend.mcp.shared_state().revalidate_write(auth)?;
            let previous_merge_yaml = backend.profiles.merge_yaml()?;
            let previous_merge_enabled_override = backend.profiles.global_merge_enabled_override();
            let res =
                backend.execute_mcp_merge_write(&next_yaml, previous_merge_enabled_override)?;
            let after_fingerprint = compute_merge_config_fingerprint(backend)?;
            let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                "pipeline_config",
                "global",
                undo_summary,
                after_fingerprint,
                McpUndoPayload::MergeConfig {
                    previous_merge_yaml,
                    previous_merge_enabled_override,
                },
            );
            let saved = backend.profiles.global_pipeline_draft().clone();
            let revision = backend.profiles.global_pipeline_revision();
            let enabled = backend.profiles.global_merge_enabled();
            let step_count = saved.steps.len();
            let (pipeline, _) = redacted_pipeline_views(backend, &saved)?;
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id: None,
                applied: true,
                action: action.to_owned(),
                step_id,
                revision,
                enabled,
                step_count,
                pipeline,
                undo_snapshot_id,
                summary: res.summary,
            })
        }
        Some(profile) => {
            backend
                .profiles
                .validate_agent_profile_pipeline_config(&profile.id, &next_cfg, &action_label)
                .map_err(|err| AppError::new(err.code, backend.redact_log_text(&err.message)))?;
            backend.mcp.shared_state().revalidate_write(auth)?;
            let previous_merge_yaml = backend.profiles.profile_merge_yaml(&profile.id)?;
            let previous_merge_enabled_override =
                backend.profiles.profile_merge_enabled_override(&profile.id);
            let res = backend.execute_mcp_profile_merge_write(
                &profile.id,
                &next_yaml,
                previous_merge_enabled_override,
            )?;
            let after_fingerprint = compute_profile_merge_config_fingerprint(backend, &profile.id)?;
            let pid_str = profile.id.as_str().to_owned();
            let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                "profile_pipeline_config",
                pid_str.clone(),
                undo_summary,
                after_fingerprint,
                McpUndoPayload::ProfileMergeConfig {
                    profile_id: profile.id.clone(),
                    previous_merge_yaml,
                    previous_merge_enabled_override,
                },
            );
            let saved = backend.profiles.profile_merge_draft(&profile.id);
            let revision = backend.profiles.profile_pipeline_revision(&profile.id)?;
            let enabled = backend.profiles.profile_merge_enabled(&profile.id);
            let step_count = saved.steps.len();
            let (pipeline, _) = redacted_pipeline_views(backend, &saved)?;
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id: Some(pid_str),
                applied: true,
                action: action.to_owned(),
                step_id,
                revision,
                enabled,
                step_count,
                pipeline,
                undo_snapshot_id,
                summary: res.summary,
            })
        }
    }
}

fn prepare_pipeline_mutation(
    backend: &Backend,
    auth: &AuthContext,
    scope: &str,
    profile_id: Option<&str>,
    expected_revision: Option<&str>,
) -> Result<(String, Option<Profile>, PipelineConfig), AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let (scope, profile) = resolve_pipeline_scope(backend, scope, profile_id)?;
    let (current_draft, current_revision) = match &profile {
        None => (
            backend.profiles.global_pipeline_draft().clone(),
            backend.profiles.global_pipeline_revision(),
        ),
        Some(p) => (
            backend.profiles.profile_merge_draft(&p.id),
            backend.profiles.profile_pipeline_revision(&p.id)?,
        ),
    };
    check_pipeline_expected_revision(expected_revision, &current_revision)?;
    Ok((scope, profile, current_draft))
}

fn handle_pipeline_upsert_step(
    backend: &mut Backend,
    auth: &AuthContext,
    scope: &str,
    profile_id: Option<&str>,
    raw_step: serde_json::Value,
    position: Option<usize>,
    expected_revision: Option<&str>,
) -> Result<McpPipelineMutationOutput, AppError> {
    let (scope, profile, current_draft) =
        prepare_pipeline_mutation(backend, auth, scope, profile_id, expected_revision)?;
    let step = parse_mcp_pipeline_step(raw_step)?;
    let step_id = step.id.clone();
    let mut next_cfg = current_draft.clone();
    let inserted = crate::config::pipeline::upsert_pipeline_step(&mut next_cfg, step, position)?;
    crate::config::pipeline::restore_and_validate_pipeline_for_agent(
        &current_draft,
        &mut next_cfg,
    )?;
    let action = if inserted { "inserted" } else { "updated" };
    let undo_summary = format!("Pipeline {action} step '{step_id}'");
    commit_agent_pipeline_mutation(
        backend,
        auth,
        PipelineMutationMeta {
            scope,
            profile,
            action,
            step_id: Some(step_id),
            undo_summary,
        },
        &current_draft,
        next_cfg,
    )
}

fn handle_pipeline_remove_step(
    backend: &mut Backend,
    auth: &AuthContext,
    scope: &str,
    profile_id: Option<&str>,
    step_id: &str,
    expected_revision: Option<&str>,
) -> Result<McpPipelineMutationOutput, AppError> {
    let (scope, profile, current_draft) =
        prepare_pipeline_mutation(backend, auth, scope, profile_id, expected_revision)?;
    let mut next_cfg = current_draft.clone();
    let removed = crate::config::pipeline::remove_pipeline_step(&mut next_cfg, step_id)?;
    if !removed {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("pipeline step '{step_id}' not found"),
        ));
    }
    crate::config::pipeline::validate_agent_pipeline_update(&current_draft, &next_cfg)?;
    let undo_summary = format!("Pipeline removed step '{step_id}'");
    commit_agent_pipeline_mutation(
        backend,
        auth,
        PipelineMutationMeta {
            scope,
            profile,
            action: "removed",
            step_id: Some(step_id.to_owned()),
            undo_summary,
        },
        &current_draft,
        next_cfg,
    )
}

fn handle_pipeline_reorder(
    backend: &mut Backend,
    auth: &AuthContext,
    scope: &str,
    profile_id: Option<&str>,
    step_ids: &[String],
    expected_revision: Option<&str>,
) -> Result<McpPipelineMutationOutput, AppError> {
    let (scope, profile, current_draft) =
        prepare_pipeline_mutation(backend, auth, scope, profile_id, expected_revision)?;
    let mut next_cfg = current_draft.clone();
    crate::config::pipeline::reorder_pipeline_steps(&mut next_cfg, step_ids)?;
    crate::config::pipeline::validate_agent_pipeline_update(&current_draft, &next_cfg)?;
    let undo_summary = format!("Pipeline reordered {} steps", step_ids.len());
    commit_agent_pipeline_mutation(
        backend,
        auth,
        PipelineMutationMeta {
            scope,
            profile,
            action: "reordered",
            step_id: None,
            undo_summary,
        },
        &current_draft,
        next_cfg,
    )
}

fn handle_pipeline_set_enabled(
    backend: &mut Backend,
    auth: &AuthContext,
    scope: &str,
    profile_id: Option<&str>,
    enabled: bool,
    expected_revision: Option<&str>,
) -> Result<McpPipelineMutationOutput, AppError> {
    let (scope, profile, current_draft) =
        prepare_pipeline_mutation(backend, auth, scope, profile_id, expected_revision)?;
    let action = if enabled { "enabled" } else { "disabled" };
    let action_label = format!("agent pipeline {action}");
    let effective_next = if enabled {
        current_draft.clone()
    } else {
        PipelineConfig::default()
    };
    let redact_err = |err: AppError| AppError::new(err.code, backend.redact_log_text(&err.message));
    match profile {
        None => {
            backend
                .profiles
                .validate_agent_global_pipeline_toggle(&effective_next, &action_label)
                .map_err(redact_err)?;
            backend.mcp.shared_state().revalidate_write(auth)?;
            let previous_merge_yaml = backend.profiles.merge_yaml()?;
            let previous_merge_enabled_override = backend.profiles.global_merge_enabled_override();
            let res = backend.execute_mcp_merge_enabled(enabled)?;
            let after_fingerprint = compute_merge_config_fingerprint(backend)?;
            let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                "pipeline_config",
                "global",
                format!("Global pipeline {action}"),
                after_fingerprint,
                McpUndoPayload::MergeConfig {
                    previous_merge_yaml,
                    previous_merge_enabled_override,
                },
            );
            let saved = backend.profiles.global_pipeline_draft().clone();
            let revision = backend.profiles.global_pipeline_revision();
            let current_enabled = backend.profiles.global_merge_enabled();
            let step_count = saved.steps.len();
            let (pipeline, _) = redacted_pipeline_views(backend, &saved)?;
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id: None,
                applied: true,
                action: action.to_owned(),
                step_id: None,
                revision,
                enabled: current_enabled,
                step_count,
                pipeline,
                undo_snapshot_id,
                summary: res.summary,
            })
        }
        Some(profile) => {
            backend
                .profiles
                .validate_agent_profile_pipeline_toggle(&profile.id, &effective_next, &action_label)
                .map_err(redact_err)?;
            backend.mcp.shared_state().revalidate_write(auth)?;
            let previous_merge_yaml = backend.profiles.profile_merge_yaml(&profile.id)?;
            let previous_merge_enabled_override =
                backend.profiles.profile_merge_enabled_override(&profile.id);
            let res = backend.execute_mcp_profile_merge_enabled(&profile.id, enabled)?;
            let after_fingerprint = compute_profile_merge_config_fingerprint(backend, &profile.id)?;
            let pid_str = profile.id.as_str().to_owned();
            let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                "profile_pipeline_config",
                pid_str.clone(),
                format!("Profile '{}' pipeline {action}", profile.name),
                after_fingerprint,
                McpUndoPayload::ProfileMergeConfig {
                    profile_id: profile.id.clone(),
                    previous_merge_yaml,
                    previous_merge_enabled_override,
                },
            );
            let saved = backend.profiles.profile_merge_draft(&profile.id);
            let revision = backend.profiles.profile_pipeline_revision(&profile.id)?;
            let current_enabled = backend.profiles.profile_merge_enabled(&profile.id);
            let step_count = saved.steps.len();
            let (pipeline, _) = redacted_pipeline_views(backend, &saved)?;
            Ok(McpPipelineMutationOutput {
                scope,
                profile_id: Some(pid_str),
                applied: true,
                action: action.to_owned(),
                step_id: None,
                revision,
                enabled: current_enabled,
                step_count,
                pipeline,
                undo_snapshot_id,
                summary: res.summary,
            })
        }
    }
}

fn handle_pipeline_preview(
    backend: &Backend,
    scope: &str,
    profile_id: Option<&str>,
    pipeline_yaml: Option<&str>,
    raw_steps: Option<Vec<serde_json::Value>>,
) -> Result<McpPipelinePreviewOutput, AppError> {
    let normalized = scope.trim().to_ascii_lowercase();
    if !matches!(normalized.as_str(), "global" | "profile") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "scope must be 'global' or 'profile'",
        ));
    }
    let target = if normalized == "profile" {
        resolve_profile_target(backend, profile_id, None, true)?
    } else {
        resolve_global_script_preview_profile(backend, profile_id)?
    };
    let (scope_id, current_draft, revision) = if normalized == "profile" {
        (
            Some(&target.id),
            backend.profiles.profile_merge_draft(&target.id),
            backend.profiles.profile_pipeline_revision(&target.id)?,
        )
    } else {
        (
            None,
            backend.profiles.global_pipeline_draft().clone(),
            backend.profiles.global_pipeline_revision(),
        )
    };
    let mut candidate = match (pipeline_yaml, raw_steps) {
        (Some(yaml), None) => crate::config::parse_merge_yaml(yaml)?,
        (None, Some(items)) => {
            let mut steps = Vec::with_capacity(items.len());
            for item in items {
                steps.push(parse_mcp_pipeline_step(item)?);
            }
            let cfg = crate::config::pipeline::PipelineConfig {
                version: crate::config::pipeline::PIPELINE_SCHEMA_VERSION,
                steps,
            };
            cfg.validate()?;
            cfg
        }
        _ => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "verge_pipeline_preview requires exactly one of 'pipeline_yaml' or 'steps'",
            ));
        }
    };
    crate::config::pipeline::restore_pipeline_placeholders(&current_draft, &mut candidate)?;
    let sensitive = backend.sensitive_values();
    let sensitive_refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &sensitive_refs);
    let (diff, effective_value, raw_warnings) = backend
        .profiles
        .preview_pipeline_diff_ephemeral(
            scope_id,
            &target.id,
            &candidate,
            &backend.config.secret,
            &sensitive_refs,
        )
        .map_err(|err| AppError::new(err.code, redact(&err.message)))?;
    let has_enabled_js = candidate
        .steps
        .iter()
        .any(|step| step.enabled && matches!(step.op, crate::config::pipeline::PipelineOp::Js(_)));
    let mihomo_candidate = if has_enabled_js {
        crate::config::sanitize_redacted_value_for_mihomo_check(&effective_value)
    } else {
        effective_value
    };
    let (mihomo_valid, mihomo_validation_error) =
        match backend.validate_compiled_offline(&mihomo_candidate) {
            Ok(()) => (true, None),
            Err(err) => (false, Some(redact(&err.message))),
        };
    let (pipeline, _) = redacted_pipeline_views_with_refs(backend, &candidate, &sensitive_refs)?;
    let warnings = raw_warnings
        .into_iter()
        .map(|w| McpPipelineWarning {
            step_id: w.step_id,
            message: redact(&w.message),
        })
        .collect();
    Ok(McpPipelinePreviewOutput {
        scope: normalized,
        profile_id: target.id.as_str().to_owned(),
        profile_name: target.name,
        revision,
        mihomo_valid,
        mihomo_validation_error,
        changed_keys: diff.changed_keys,
        changes: diff
            .changes
            .into_iter()
            .map(|item| McpMergeKeyChange {
                key: item.key,
                change_kind: item.change_kind,
                before: item.before,
                after: item.after,
            })
            .collect(),
        warnings,
        pipeline,
        note: diff.note,
    })
}

#[cfg(test)]
mod pipeline_js_tests;

fn compute_node_pool_fingerprint(backend: &Backend) -> String {
    let snapshot = backend.profiles.nodes().snapshot_file();
    let payload = serde_json::to_vec(&("node-pool:v1", &snapshot.nodes, &snapshot.hidden_refs))
        .unwrap_or_default();
    hex::encode(Sha256::digest(payload))
}

fn to_mcp_node_references(
    refs: Vec<crate::config::DetailedNodeReference>,
) -> Vec<McpNodeReference> {
    refs.into_iter()
        .map(|r| McpNodeReference {
            scope: r.scope,
            profile_id: r.profile_id,
            profile_name: r.profile_name,
            pipeline_enabled: r.pipeline_enabled,
            step_id: r.step_id,
            step_name: r.step_name,
            step_enabled: r.step_enabled,
        })
        .collect()
}

pub(super) fn handle_nodes_list(
    backend: &mut Backend,
    source: &str,
    profile_id: Option<&str>,
    include_hidden: bool,
) -> Result<McpNodesListOutput, AppError> {
    let normalized = source.trim().to_ascii_lowercase();
    if !matches!(
        normalized.as_str(),
        "all" | "manual" | "subscription" | "provider"
    ) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "source must be 'all', 'manual', 'subscription', or 'provider'",
        ));
    }

    let filter_profile = match profile_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let pid = ProfileId::parse(raw)?;
            if !backend.profiles.list().iter().any(|p| p.id == pid) {
                return Err(AppError::new(
                    ErrorCode::NotFound,
                    format!("profile '{raw}' not found"),
                ));
            }
            Some(pid)
        }
        None => None,
    };

    let revision = backend.profiles.nodes().revision();
    let mut nodes = Vec::new();
    let mut hidden_filtered_count = 0usize;
    let mut warnings = Vec::new();

    let mut references_by_id = backend.profiles.node_references_by_id();
    let want_manual = matches!(normalized.as_str(), "all" | "manual");
    let want_subscription = matches!(normalized.as_str(), "all" | "subscription");

    // Pre-build owned metadata (node_id -> (effective_name, content_fp)) once so
    // node listing performs zero O(n²) scans and never re-parses source.yaml per node.
    let mut node_meta_by_id: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::with_capacity(backend.profiles.nodes().list().len());
    for record in backend.profiles.nodes().list() {
        node_meta_by_id.insert(
            record.node_id.clone(),
            (record.effective_name(), record.content_fp.clone()),
        );
    }

    let sub_entries = if want_subscription {
        let (entries, sub_warnings) = backend
            .profiles
            .subscription_nodes_lenient(filter_profile.as_ref())?;
        warnings.extend(sub_warnings);
        entries
    } else {
        Vec::new()
    };
    for entry in &sub_entries {
        node_meta_by_id
            .entry(entry.node_id.clone())
            .or_insert_with(|| (entry.name.clone(), entry.content_fp.clone()));
    }

    // If any visible manual/subscription metric references a dialer ID outside the
    // already-loaded set (e.g. `source=manual` or `profile_id` filter with a
    // cross-profile subscription relay), load all subscription nodes once.
    let metrics_store = backend.profiles.node_metrics();
    let needs_extra_sub_meta = (want_manual
        && backend.profiles.nodes().list().iter().any(|record| {
            metrics_store
                .list_for_node(&record.node_id)
                .into_iter()
                .any(|entry| {
                    entry
                        .dialers
                        .iter()
                        .any(|dialer_id| !node_meta_by_id.contains_key(dialer_id))
                })
        }))
        || (want_subscription
            && filter_profile.is_some()
            && sub_entries.iter().any(|entry| {
                metrics_store
                    .list_for_node(&entry.node_id)
                    .into_iter()
                    .any(|metric| {
                        metric
                            .dialers
                            .iter()
                            .any(|dialer_id| !node_meta_by_id.contains_key(dialer_id))
                    })
            }));
    if needs_extra_sub_meta
        && let Ok((all_subs, _)) = backend.profiles.subscription_nodes_lenient(None)
    {
        for entry in all_subs {
            node_meta_by_id
                .entry(entry.node_id)
                .or_insert((entry.name, entry.content_fp));
        }
    }

    if want_manual {
        let metrics_store = backend.profiles.node_metrics();
        for record in backend.profiles.nodes().list() {
            if record.hidden && !include_hidden {
                hidden_filtered_count += 1;
                continue;
            }
            let protocol = record
                .proxy_mapping()
                .and_then(|map| map.get(serde_yaml::Value::String("type".to_owned())))
                .and_then(serde_yaml::Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown".to_owned());
            let redacted_proxy = crate::config::redact_yaml_value(&record.proxy);
            let proxy_json = serde_json::to_value(redacted_proxy).ok();
            let references = to_mcp_node_references(
                references_by_id.remove(&record.node_id).unwrap_or_default(),
            );
            let node_ref = format!("manual:{}", record.node_id);
            let native_dialer = record.proxy_mapping().and_then(extract_dialer_name);
            let observation = match native_dialer.as_deref() {
                None => metrics_store.get(&record.node_id, &[]),
                Some(dialer_name) => metrics_store
                    .list_for_node(&record.node_id)
                    .into_iter()
                    .find(|entry| {
                        entry
                            .dialers
                            .last()
                            .and_then(|id| node_meta_by_id.get(id.as_str()))
                            .is_some_and(|(name, _)| name == dialer_name)
                    }),
            };
            let metrics = observation.map(|entry| {
                let stale = is_metric_stale(
                    entry,
                    &record.content_fp,
                    native_dialer.as_deref(),
                    None,
                    &node_meta_by_id,
                );
                to_mcp_node_metrics(entry, stale)
            });
            let delay_ms = metrics
                .as_ref()
                .filter(|m| !m.revision_stale)
                .and_then(|m| m.delay_ms);
            nodes.push(McpNodePoolEntry {
                source: "manual".to_owned(),
                source_label: "Manual".to_owned(),
                origin: "manual".to_owned(),
                node_id: Some(record.node_id.clone()),
                node_ref,
                name: record.effective_name(),
                display_name: record.display_name.clone(),
                protocol,
                hidden: record.hidden,
                read_only: false,
                tags: record.tags.clone(),
                profile_id: None,
                profile_name: None,
                provider: None,
                content_fp: Some(record.content_fp.clone()),
                endpoint_fp: record.endpoint_fp(),
                proxy: proxy_json,
                delay_ms,
                metrics,
                references,
                created_at: Some(record.created_at),
                updated_at: Some(record.updated_at),
            });
        }
    }

    if want_subscription {
        let metrics_store = backend.profiles.node_metrics();
        let mut sub_by_profile_and_name: std::collections::HashMap<
            &str,
            std::collections::HashMap<&str, usize>,
        > = std::collections::HashMap::new();
        for (idx, entry) in sub_entries.iter().enumerate() {
            sub_by_profile_and_name
                .entry(entry.profile_id.as_str())
                .or_default()
                .entry(entry.name.as_str())
                .or_insert(idx);
        }

        for entry in &sub_entries {
            if entry.hidden && !include_hidden {
                hidden_filtered_count += 1;
                continue;
            }
            let redacted_proxy = crate::config::redact_yaml_value(&entry.proxy);
            let proxy_json = serde_json::to_value(redacted_proxy).ok();
            let native_dialers =
                resolve_subscription_native_dialers(entry, &sub_entries, &sub_by_profile_and_name);
            let observation = match native_dialers.as_deref() {
                Some(dialers) => metrics_store.get(&entry.node_id, dialers),
                None => None,
            };
            let metrics = observation.map(|item| {
                let stale = match native_dialers.as_deref() {
                    Some(expected) => is_metric_stale(
                        item,
                        &entry.content_fp,
                        None,
                        Some(expected),
                        &node_meta_by_id,
                    ),
                    None => true,
                };
                to_mcp_node_metrics(item, stale)
            });
            let delay_ms = metrics
                .as_ref()
                .filter(|m| !m.revision_stale)
                .and_then(|m| m.delay_ms);
            nodes.push(McpNodePoolEntry {
                source: "subscription".to_owned(),
                source_label: "Subscription".to_owned(),
                origin: "subscription".to_owned(),
                node_id: Some(entry.node_id.clone()),
                node_ref: entry.node_ref.clone(),
                name: entry.name.clone(),
                display_name: None,
                protocol: entry.protocol.clone(),
                hidden: entry.hidden,
                read_only: true,
                tags: Vec::new(),
                profile_id: Some(entry.profile_id.clone()),
                profile_name: Some(entry.profile_name.clone()),
                provider: None,
                content_fp: Some(entry.content_fp.clone()),
                endpoint_fp: entry.endpoint_fp.clone(),
                proxy: proxy_json,
                delay_ms,
                metrics,
                references: to_mcp_node_references(
                    references_by_id.remove(&entry.node_id).unwrap_or_default(),
                ),
                created_at: None,
                updated_at: None,
            });
        }
    }

    if matches!(normalized.as_str(), "all" | "provider") {
        let active_profile = backend.profiles.selected().and_then(|active_id| {
            backend
                .profiles
                .list()
                .iter()
                .find(|p| &p.id == active_id)
                .cloned()
        });
        let should_query_live = match (&filter_profile, &active_profile) {
            (Some(target), Some(active)) => target == &active.id,
            (None, Some(_)) => true,
            _ => false,
        };
        if let Some(active) = active_profile.filter(|_| should_query_live) {
            match backend.live_provider_nodes() {
                Ok(live_nodes) => {
                    for item in live_nodes {
                        let node_ref = crate::domain::provider_node_ref(
                            &active.id,
                            &item.provider,
                            &item.name,
                        );
                        let hidden = backend.profiles.nodes().is_ref_hidden(&node_ref);
                        if hidden && !include_hidden {
                            hidden_filtered_count += 1;
                            continue;
                        }
                        // Strictly read-only Provider projection: NEVER fabricate
                        // credentials, proxy mappings, endpoint_fp, or content_fp.
                        nodes.push(McpNodePoolEntry {
                            source: "provider".to_owned(),
                            source_label: "Provider".to_owned(),
                            origin: "provider".to_owned(),
                            node_id: None,
                            node_ref,
                            name: item.name,
                            display_name: None,
                            protocol: item.protocol,
                            hidden,
                            read_only: true,
                            tags: Vec::new(),
                            profile_id: Some(active.id.as_str().to_owned()),
                            profile_name: Some(active.name.clone()),
                            provider: Some(item.provider),
                            content_fp: None,
                            endpoint_fp: None,
                            proxy: None,
                            delay_ms: item.delay,
                            metrics: None,
                            references: Vec::new(),
                            created_at: None,
                            updated_at: None,
                        });
                    }
                }
                Err(error) => {
                    warnings.push(format!(
                        "live provider nodes unavailable (Mihomo runtime not ready): {}",
                        error.message
                    ));
                }
            }
        }
    }

    let total_count = nodes.len();
    Ok(McpNodesListOutput {
        revision,
        source: normalized,
        include_hidden,
        total_count,
        hidden_filtered_count,
        nodes,
        warnings,
    })
}

fn handle_node_upsert(
    backend: &mut Backend,
    auth: &AuthContext,
    input: McpNodeUpsertInput,
) -> Result<McpNodeUpsertOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;

    let previous_snapshot = backend.profiles.nodes().snapshot_file();
    let now = super::unix_timestamp()?;

    let mut output = backend.execute_node_pool_upsert(
        super::NodePoolUpsertArgs {
            node_id: input.node_id,
            display_name: input.display_name,
            tags: input.tags,
            uri: input.uri,
            yaml: input.yaml,
            proxy: input.proxy,
            expected_revision: input.expected_revision,
        },
        now,
        true,
        "verge_node_upsert",
    )?;

    let after_fingerprint = compute_node_pool_fingerprint(backend);
    let undo_target = if output.count > 1 {
        format!("batch:{}", output.count)
    } else {
        output.node_id.clone()
    };
    let undo_summary = if output.count > 1 {
        format!("Created {} manual nodes", output.count)
    } else {
        let action_label = if output.created { "Created" } else { "Updated" };
        let effective_name = output.node["effective_name"]
            .as_str()
            .unwrap_or(output.node_id.as_str());
        format!(
            "{action_label} manual node '{effective_name}' ({})",
            output.node_id
        )
    };
    output.undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "node_pool",
        undo_target,
        undo_summary,
        after_fingerprint,
        McpUndoPayload::NodePool {
            previous_nodes: previous_snapshot.nodes,
            previous_hidden_refs: previous_snapshot.hidden_refs,
        },
    );

    Ok(output)
}

fn handle_node_set_hidden(
    backend: &mut Backend,
    auth: &AuthContext,
    node_id: Option<&str>,
    node_ref: Option<&str>,
    hidden: bool,
    expected_revision: Option<u64>,
) -> Result<McpNodeSetHiddenOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let previous_snapshot = backend.profiles.nodes().snapshot_file();
    let mut output = backend.execute_node_set_hidden(
        node_id.map(str::to_owned),
        node_ref.map(str::to_owned),
        hidden,
        expected_revision,
        super::unix_timestamp()?,
    )?;
    if output.changed {
        let target = &output.target;
        output.undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
            "node_pool",
            target.clone(),
            format!("{} node '{target}'", if hidden { "Hid" } else { "Unhid" }),
            compute_node_pool_fingerprint(backend),
            McpUndoPayload::NodePool {
                previous_nodes: previous_snapshot.nodes,
                previous_hidden_refs: previous_snapshot.hidden_refs,
            },
        );
    }
    Ok(output)
}

fn redact_json_strings_with(value: &mut serde_json::Value, redact: &impl Fn(&str) -> String) {
    match value {
        serde_json::Value::String(s) => {
            *s = redact(s);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_strings_with(item, redact);
            }
        }
        serde_json::Value::Object(map) => {
            for val in map.values_mut() {
                redact_json_strings_with(val, redact);
            }
        }
        _ => {}
    }
}

fn redact_composed_recipe_for_mcp(
    backend: &Backend,
    recipe: &crate::domain::ComposedRecipe,
) -> Result<serde_json::Value, AppError> {
    let mut json_val = serde_json::to_value(recipe).map_err(|err| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize composed recipe: {err}"),
        )
    })?;
    if let Some(obj) = json_val.as_object_mut() {
        // Redact `verge-merge` at root level so top-level Clash/Mihomo keys (`dns`,
        // `geox-url`, `proxy-providers`, `authentication`, `secret`, etc.) retain full context.
        if let Some(merge_val) = obj.get_mut("verge-merge") {
            let yaml_val = serde_yaml::to_value(&*merge_val).map_err(|err| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to normalize verge-merge for redaction: {err}"),
                )
            })?;
            let redacted_yaml = crate::config::redact_yaml_value(&yaml_val);
            *merge_val = serde_json::to_value(&redacted_yaml).map_err(|err| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to encode redacted verge-merge: {err}"),
                )
            })?;
        }
        // Redact `verge-groups` via redact_yaml_value so any group healthcheck `url` credentials/queries are scrubbed.
        if let Some(groups_val) = obj.get_mut("verge-groups") {
            let yaml_val = serde_yaml::to_value(&*groups_val).map_err(|err| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to normalize verge-groups for redaction: {err}"),
                )
            })?;
            let redacted_yaml = crate::config::redact_yaml_value(&yaml_val);
            *groups_val = serde_json::to_value(&redacted_yaml).map_err(|err| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to encode redacted verge-groups: {err}"),
                )
            })?;
        }
    }
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    redact_json_strings_with(&mut json_val, &redact);
    Ok(json_val)
}

fn handle_get_composition(
    backend: &Backend,
    profile_id: Option<&str>,
    name: Option<&str>,
) -> Result<McpCompositionOutput, AppError> {
    let profile = resolve_profile_target(backend, profile_id, name, true)?;
    let recipe = backend.profiles.composed_recipe(&profile.id)?;
    let needed_ids: std::collections::HashSet<&str> = recipe
        .nodes
        .iter()
        .map(|entry| entry.node_id.trim())
        .filter(|id| !id.is_empty())
        .collect();
    let resolved_pool = backend.profiles.pool_proxies_for_ids(Some(&needed_ids))?;
    let mut missing_node_ids: Vec<String> = Vec::new();
    for entry in &recipe.nodes {
        let trimmed = entry.node_id.trim();
        if !trimmed.is_empty()
            && !resolved_pool.contains_key(trimmed)
            && !missing_node_ids.iter().any(|existing| existing == trimmed)
        {
            missing_node_ids.push(trimmed.to_owned());
        }
    }
    let has_previous_snapshot = backend
        .profiles
        .paths()
        .profile_previous_file(profile.id.as_str())
        .is_file();
    let redacted_recipe = redact_composed_recipe_for_mcp(backend, &recipe)?;
    Ok(McpCompositionOutput {
        profile_id: profile.id.as_str().to_owned(),
        profile_name: profile.name,
        recipe: redacted_recipe,
        has_previous_snapshot,
        missing_node_ids,
    })
}

fn find_composed_profiles_referencing_node(backend: &Backend, node_id: &str) -> Vec<String> {
    let target = node_id.trim();
    let mut affected = Vec::new();
    for profile in backend.profiles.list() {
        if !profile.is_composed() {
            continue;
        }
        if let Ok(recipe) = backend.profiles.composed_recipe(&profile.id)
            && recipe
                .nodes
                .iter()
                .any(|entry| entry.node_id.trim() == target)
        {
            affected.push(format!("{} ({})", profile.name, profile.id.as_str()));
        }
    }
    affected
}

fn compute_network_test_config_fingerprint(backend: &Backend) -> Result<String, AppError> {
    sha256_json(
        "network_test_config:v1",
        &(&backend.network_test_sites, &backend.ip_provider_settings),
    )
}

fn redact_custom_provider_url_for_mcp(raw: &str, redact: &impl Fn(&str) -> String) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = url::Url::parse(trimmed) {
        let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
        let has_non_root_path = !matches!(parsed.path(), "" | "/");
        let has_query_or_frag = parsed.query().is_some() || parsed.fragment().is_some();
        if has_userinfo || has_non_root_path || has_query_or_frag {
            if let Some(host) = parsed.host_str() {
                let port_part = parsed.port().map_or(String::new(), |p| format!(":{p}"));
                return format!("{}://{host}{port_part}/[REDACTED]", parsed.scheme());
            }
            return "[REDACTED_URL]".to_owned();
        }
    }
    let scrubbed = redact(trimmed);
    if scrubbed != trimmed {
        "[REDACTED_URL]".to_owned()
    } else {
        scrubbed
    }
}

fn broadcast_network_test_state(backend: &Backend, server: &Arc<crate::ipc::IpcServer>) {
    tray::send_response(
        server,
        crate::ui::UiResponse::NetworkTest {
            request: crate::domain::NetworkTestCommand::GetState,
            result: Ok(crate::domain::NetworkTestCommandOutput::State(
                crate::domain::NetworkTestConfigSnapshot {
                    custom_sites: backend.network_test_sites.clone(),
                    ip_provider: backend.ip_provider_settings.clone(),
                },
            )),
        },
    );
}

fn redact_test_site_url_for_mcp(raw: &str, redact: &impl Fn(&str) -> String) -> String {
    let trimmed = raw.trim();
    if trimmed.contains('@') || trimmed.contains('?') || trimmed.contains('#') {
        return "[REDACTED_URL]".to_owned();
    }
    let scrubbed = redact(trimmed);
    if scrubbed != trimmed {
        "[REDACTED_URL]".to_owned()
    } else {
        scrubbed
    }
}

fn build_network_test_config_output(backend: &Backend) -> McpNetworkTestConfigOutput {
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    let custom_sites = backend
        .network_test_sites
        .iter()
        .map(|s| McpNetworkTestSite {
            id: s.id.clone(),
            name: redact(&s.name),
            url: redact_test_site_url_for_mcp(&s.url, &redact),
            custom: s.custom,
        })
        .collect();
    let custom = &backend.ip_provider_settings.custom;
    let format = match custom.format {
        crate::domain::CustomIpResponseFormat::PlainText => "plain_text",
        crate::domain::CustomIpResponseFormat::Json => "json",
    }
    .to_owned();
    let ip_provider = McpIpProviderSettingsSummary {
        active: ip_provider_kind_label(backend.ip_provider_settings.active).to_owned(),
        custom: McpCustomIpProviderSummary {
            name: redact(&custom.name),
            ipv4_url: redact_custom_provider_url_for_mcp(&custom.ipv4_url, &redact),
            ipv6_url: redact_custom_provider_url_for_mcp(&custom.ipv6_url, &redact),
            format,
            mapping: McpCustomIpFieldMapping {
                ip_path: custom.mapping.ip_path.clone(),
                country_path: custom.mapping.country_path.clone(),
                region_path: custom.mapping.region_path.clone(),
                city_path: custom.mapping.city_path.clone(),
                org_path: custom.mapping.org_path.clone(),
                asn_path: custom.mapping.asn_path.clone(),
                ip_type_path: custom.mapping.ip_type_path.clone(),
            },
        },
    };
    let presets = [
        crate::domain::IpProviderKind::Auto,
        crate::domain::IpProviderKind::Cloudflare,
        crate::domain::IpProviderKind::IpSb,
        crate::domain::IpProviderKind::IpInfo,
        crate::domain::IpProviderKind::IpApiCo,
        crate::domain::IpProviderKind::Ipify,
        crate::domain::IpProviderKind::Custom,
    ]
    .into_iter()
    .map(|kind| {
        let info = crate::domain::ip_provider_preset_info(kind);
        McpIpProviderPresetInfo {
            id: ip_provider_kind_label(info.kind).to_owned(),
            label: info.label.to_owned(),
            ipv4_url: info.ipv4_url.map(str::to_owned),
            ipv6_url: info.ipv6_url.map(str::to_owned),
            format: info.format.to_owned(),
        }
    })
    .collect();
    McpNetworkTestConfigOutput {
        custom_sites,
        ip_provider,
        presets,
    }
}

fn parse_ip_provider_kind(raw: &str) -> Result<crate::domain::IpProviderKind, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(crate::domain::IpProviderKind::Auto),
        "cloudflare" => Ok(crate::domain::IpProviderKind::Cloudflare),
        "ipsb" | "ip_sb" => Ok(crate::domain::IpProviderKind::IpSb),
        "ipinfo" | "ip_info" => Ok(crate::domain::IpProviderKind::IpInfo),
        "ipapi_co" | "ip_api_co" => Ok(crate::domain::IpProviderKind::IpApiCo),
        "ipify" => Ok(crate::domain::IpProviderKind::Ipify),
        "custom" => Ok(crate::domain::IpProviderKind::Custom),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported ip_provider_active '{other}'; expected one of auto, cloudflare, ipsb, ipinfo, ipapi_co, ipify, custom"
            ),
        )),
    }
}

fn apply_network_test_config_transactional(
    backend: &mut Backend,
    target_sites: &[crate::domain::NetworkTestSite],
    target_ip_provider: &crate::domain::IpProviderSettings,
) -> Result<(), AppError> {
    let paths = backend.config.paths();
    let prev_sites = backend.network_test_sites.clone();
    let prev_provider = backend.ip_provider_settings.clone();
    let sites_changed = prev_sites != target_sites;
    let provider_changed = &prev_provider != target_ip_provider;

    if sites_changed {
        crate::config::network_test::save_custom_sites_to(
            &paths.network_test_sites_file(),
            target_sites,
        )?;
        backend.network_test_sites = target_sites.to_vec();
    }
    if provider_changed {
        match crate::config::network_test::save_ip_provider_settings_to(
            &paths.ip_provider_file(),
            target_ip_provider,
        ) {
            Ok(saved) => {
                backend.ip_provider_settings = saved;
            }
            Err(mut err) => {
                if sites_changed {
                    match crate::config::network_test::save_custom_sites_to(
                        &paths.network_test_sites_file(),
                        &prev_sites,
                    ) {
                        Ok(()) => {
                            backend.network_test_sites = prev_sites;
                        }
                        Err(rollback_err) => {
                            err.message.push_str(&format!(
                                "; rollback of network-test-sites.json also failed: {}",
                                rollback_err.message
                            ));
                        }
                    }
                }
                return Err(err);
            }
        }
    }
    Ok(())
}

fn handle_update_network_test_config(
    backend: &mut Backend,
    auth: &AuthContext,
    input: McpUpdateNetworkTestConfigInput,
) -> Result<McpUpdateNetworkTestConfigOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    if input.add_custom_site.is_none()
        && input.remove_custom_site_id.is_none()
        && input.ip_provider_active.is_none()
        && input.custom_ip_provider.is_none()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "at least one of add_custom_site, remove_custom_site_id, ip_provider_active, or custom_ip_provider must be provided",
        ));
    }

    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    let previous_sites = backend.network_test_sites.clone();
    let previous_ip_provider = backend.ip_provider_settings.clone();
    let mut next_sites = previous_sites.clone();
    let mut next_provider = previous_ip_provider.clone();
    let mut changes_summary = Vec::new();
    let mut high_risk = false;

    if let Some(ref remove_id) = input.remove_custom_site_id {
        let trimmed = remove_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "remove_custom_site_id must not be empty",
            ));
        }
        let before_len = next_sites.len();
        next_sites.retain(|site| site.id != trimmed);
        if next_sites.len() == before_len {
            return Err(AppError::new(
                ErrorCode::NotFound,
                format!("custom test site '{trimmed}' not found"),
            ));
        }
        changes_summary.push(format!("remove custom test site '{}'", redact(trimmed)));
    }

    if let Some(ref site_in) = input.add_custom_site {
        let trimmed_url = site_in.url.trim();
        if trimmed_url.contains("[REDACTED") {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "custom site URL contains a redaction placeholder",
            ));
        }
        let parsed = crate::mcp::security::validate_mcp_public_http_url(
            trimmed_url,
            false,
            "custom site URL",
        )?;
        let (clean_name, clean_url) =
            crate::domain::validate_custom_site_input(&site_in.name, parsed.as_str())?;
        if next_sites
            .iter()
            .any(|s| s.url.eq_ignore_ascii_case(&clean_url))
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "a custom test site with this URL already exists",
            ));
        }
        let site_id = crate::domain::next_custom_site_id(&next_sites);
        next_sites.push(crate::domain::NetworkTestSite {
            id: site_id,
            name: clean_name.clone(),
            url: clean_url,
            custom: true,
        });
        next_sites = crate::domain::validate_custom_sites(&next_sites)?;
        changes_summary.push(format!("add custom test site '{}'", redact(&clean_name)));
    }

    if let Some(ref active_raw) = input.ip_provider_active {
        let parsed_kind = parse_ip_provider_kind(active_raw)?;
        if parsed_kind == crate::domain::IpProviderKind::Custom
            && previous_ip_provider.active != crate::domain::IpProviderKind::Custom
        {
            high_risk = true;
        }
        next_provider.active = parsed_kind;
        changes_summary.push(format!(
            "set ip_provider.active = '{}'",
            ip_provider_kind_label(parsed_kind)
        ));
    }

    if let Some(ref custom_in) = input.custom_ip_provider {
        high_risk = true;
        let v4_raw = custom_in.ipv4_url.trim();
        let v6_raw = custom_in.ipv6_url.trim();
        if v4_raw.contains("[REDACTED") || v6_raw.contains("[REDACTED") {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "custom IP provider URL contains a redaction placeholder; supply the real HTTPS endpoint URL",
            ));
        }
        let v4_parsed = crate::mcp::security::validate_mcp_public_http_url(
            v4_raw,
            true,
            "custom IP provider ipv4_url",
        )?;
        let v6_url = if v6_raw.is_empty() {
            String::new()
        } else {
            crate::mcp::security::validate_mcp_public_http_url(
                v6_raw,
                true,
                "custom IP provider ipv6_url",
            )?
            .to_string()
        };
        let format = match custom_in
            .format
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("plain_text")
            .to_ascii_lowercase()
            .as_str()
        {
            "plain_text" => crate::domain::CustomIpResponseFormat::PlainText,
            "json" => crate::domain::CustomIpResponseFormat::Json,
            other => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unsupported custom IP provider format '{other}'; expected 'plain_text' or 'json'"),
                ));
            }
        };
        let mapping = custom_in.mapping.as_ref().map_or_else(
            crate::domain::CustomIpFieldMapping::default,
            |m| crate::domain::CustomIpFieldMapping {
                ip_path: m.ip_path.clone(),
                country_path: m.country_path.clone(),
                region_path: m.region_path.clone(),
                city_path: m.city_path.clone(),
                org_path: m.org_path.clone(),
                asn_path: m.asn_path.clone(),
                ip_type_path: m.ip_type_path.clone(),
            },
        );
        next_provider.custom = crate::domain::CustomIpProviderConfig {
            name: custom_in.name.trim().to_owned(),
            ipv4_url: v4_parsed.to_string(),
            ipv6_url: v6_url,
            format,
            mapping,
        };
        changes_summary.push(format!(
            "update custom IP provider '{}'",
            redact(&next_provider.custom.name)
        ));
    }

    next_provider = crate::domain::normalize_ip_provider_settings(&next_provider)?;
    if next_provider.active == crate::domain::IpProviderKind::Custom {
        crate::mcp::security::validate_mcp_public_http_url(
            &next_provider.custom.ipv4_url,
            true,
            "custom IP provider ipv4_url",
        )?;
        if !next_provider.custom.ipv6_url.trim().is_empty() {
            crate::mcp::security::validate_mcp_public_http_url(
                &next_provider.custom.ipv6_url,
                true,
                "custom IP provider ipv6_url",
            )?;
        }
    }

    let confirmed = input.confirmed.unwrap_or(false);
    if high_risk && !confirmed {
        let current = build_network_test_config_output(backend);
        return Ok(McpUpdateNetworkTestConfigOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning: Some(
                "Configuring or enabling a custom IP/ASN probe provider routes exit-IP probes to the configured third-party HTTPS endpoint. Confirm with the user and re-call with confirmed: true.".into(),
            ),
            changes_summary,
            current,
            snapshot_id: None,
            summary: "Confirmation required before changing custom IP provider settings".into(),
        });
    }

    drop(redact);
    drop(refs);
    drop(sensitive);
    apply_network_test_config_transactional(backend, &next_sites, &next_provider)?;
    let after_fingerprint = compute_network_test_config_fingerprint(backend)?;
    let summary = format!(
        "Updated network test config ({})",
        changes_summary.join(", ")
    );
    let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "network_test_config",
        "network_test",
        summary.clone(),
        after_fingerprint,
        McpUndoPayload::NetworkTestConfig {
            previous_sites,
            previous_ip_provider,
        },
    );
    let current = build_network_test_config_output(backend);
    Ok(McpUpdateNetworkTestConfigOutput {
        applied: true,
        needs_confirmation: false,
        risk: if high_risk { "high" } else { "low" }.into(),
        impact_warning: None,
        changes_summary,
        current,
        snapshot_id,
        summary,
    })
}

fn commit_node_delay_metrics(
    backend: &mut Backend,
    auth: &AuthContext,
    url: String,
    timeout_ms: u32,
    items: Vec<crate::domain::NodeDelayCompletedItem>,
    metrics: Vec<(bool, String, crate::config::NodeMetricsEntry)>,
) -> Result<McpNodeDelayTestOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let mut pending_refs = Vec::new();
    let mut observations = Vec::new();
    for (is_manual, node_ref, entry) in metrics {
        if !is_manual || backend.profiles.nodes().get(&entry.node_id).is_some() {
            pending_refs.push(node_ref);
            observations.push(entry);
        }
    }
    let mut saved_refs = std::collections::HashSet::new();
    if !observations.is_empty() {
        match backend.profiles.record_node_metrics_batch(observations) {
            Ok(flags) => {
                for (node_ref, saved) in pending_refs.into_iter().zip(flags) {
                    if saved {
                        saved_refs.insert(node_ref);
                    }
                }
            }
            Err(error) => {
                backend.log_app("error", format!("保存节点延迟指标失败: {}", error.message));
            }
        }
    }

    let mut reachable_count = 0usize;
    let results: Vec<McpNodeDelayResultItem> = items
        .into_iter()
        .map(|item| {
            let reachable = item.delay_ms.is_some_and(|ms| ms > 0) && item.error.is_none();
            if reachable {
                reachable_count += 1;
            }
            let saved_for_item = reachable && saved_refs.contains(&item.node_ref);
            McpNodeDelayResultItem {
                node_ref: item.node_ref,
                delay_ms: item.delay_ms,
                reachable,
                error: item.error.map(|e| backend.redact_log_text(&e.message)),
                metrics_saved: saved_for_item,
            }
        })
        .collect();

    let tested_count = results.len();
    let summary = format!(
        "Tested delay for {tested_count} node pool target(s) ({reachable_count} reachable)"
    );
    Ok(McpNodeDelayTestOutput {
        url,
        timeout_ms,
        tested_count,
        reachable_count,
        results,
        summary,
    })
}

fn commit_node_route_comparison_metrics(
    backend: &mut Backend,
    auth: &AuthContext,
    node_id: String,
    manual_node_ids: &std::collections::HashSet<String>,
    provider: String,
    routes: Vec<CompletedRouteCompareItem>,
    server: &Arc<crate::ipc::IpcServer>,
) -> Result<McpNodeCompareRoutesOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let manual_survives = |id: &str| {
        !manual_node_ids.contains(id) || backend.profiles.nodes().get(id).is_some()
    };
    let exit_survives = manual_survives(&node_id);
    let mut surviving_indices = std::collections::HashSet::new();
    let mut rows_to_save = Vec::new();
    if exit_survives {
        for (idx, r) in routes.iter().enumerate() {
            if r.entry.dialers.iter().all(|d| manual_survives(d)) {
                surviving_indices.insert(idx);
                rows_to_save.push(r.entry.clone());
            }
        }
    }
    let save_ok = if rows_to_save.is_empty() {
        false
    } else {
        match backend.profiles.save_route_comparison(rows_to_save.clone()) {
            Ok(()) => true,
            Err(error) => {
                backend.log_app("error", format!("保存路由对比指标失败: {}", error.message));
                false
            }
        }
    };
    if !rows_to_save.is_empty() {
        server.broadcast_gui_realtime(crate::domain::RealtimeEvent::NodeRoutesCompared(Ok(
            rows_to_save,
        )));
    }

    let mut succeeded_count = 0usize;
    let items: Vec<McpNodeRouteCompareItem> = routes
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            let has_data =
                r.entry.delay_ms.is_some() || r.entry.ipv4.is_some() || r.entry.ipv6.is_some();
            if has_data {
                succeeded_count += 1;
            }
            McpNodeRouteCompareItem {
                node_id: r.entry.node_id,
                dialers: r.entry.dialers,
                revision: r.entry.revision,
                delay_ms: r.entry.delay_ms,
                ipv4: r.entry.ipv4.as_ref().map(to_mcp_ip_observation),
                ipv6: r.entry.ipv6.as_ref().map(to_mcp_ip_observation),
                delay_error: r.delay_error.map(|e| backend.redact_log_text(&e)),
                ip_error: r.ip_error.map(|e| backend.redact_log_text(&e)),
                probed_at: r.entry.probed_at,
                metrics_saved: save_ok && surviving_indices.contains(&idx),
            }
        })
        .collect();
    let route_count = items.len();
    let summary = format!(
        "Compared {route_count} route(s) for node '{node_id}' ({succeeded_count} succeeded, provider={provider})"
    );
    Ok(McpNodeCompareRoutesOutput {
        node_id,
        provider,
        route_count,
        succeeded_count,
        routes: items,
        summary,
    })
}

fn compute_rulesets_fingerprint(backend: &Backend) -> Result<String, AppError> {
    let paths = backend.profiles.paths();
    let custom = crate::config::rulesets::load_custom(&paths)?;
    sha256_json("rulesets:v1", &custom)
}

fn redact_ruleset_for_mcp(backend: &Backend, rule: &crate::domain::RuleSet) -> McpRuleSetItem {
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    let redacted_url = rule.url.as_deref().map(|raw| {
        if raw.contains('@') || raw.contains('?') {
            "[REDACTED_URL]".to_owned()
        } else {
            let scrubbed = redact(raw);
            if scrubbed != raw {
                "[REDACTED_URL]".to_owned()
            } else {
                scrubbed
            }
        }
    });
    McpRuleSetItem {
        id: rule.id.clone(),
        name: redact(&rule.name),
        category: redact(&rule.category),
        source: rule.source.clone(),
        behavior: rule.behavior.clone(),
        format: rule.format.clone(),
        url: redacted_url,
        has_managed_file: rule.source == "file" && rule.path.is_some(),
        payload: rule.payload.iter().map(|line| redact(line)).collect(),
        interval: rule.interval,
        builtin: rule.builtin,
    }
}

fn handle_rulesets_list(backend: &Backend) -> Result<McpRuleSetsListOutput, AppError> {
    let paths = backend.profiles.paths();
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    let rulesets = crate::config::rulesets::load(&paths)?
        .iter()
        .map(|rule| redact_ruleset_for_mcp(backend, rule))
        .collect();
    let (raw_references, raw_unreadable) = backend.rule_set_references();
    let references = raw_references
        .into_iter()
        .map(|(k, names)| (k, names.into_iter().map(|n| redact(&n)).collect()))
        .collect();
    let unreadable = raw_unreadable.into_iter().map(|u| redact(&u)).collect();
    let templates = crate::config::rulesets::templates()
        .into_iter()
        .map(|(id, routing)| McpRoutingTemplate { id, routing })
        .collect();
    Ok(McpRuleSetsListOutput {
        rulesets,
        references,
        unreadable,
        templates,
    })
}

fn handle_ruleset_upsert(
    backend: &mut Backend,
    auth: &AuthContext,
    input: McpRuleSetUpsertInput,
) -> Result<McpRuleSetUpsertOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let source = input.source.trim().to_ascii_lowercase();
    if source == "file" {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            "Local file-backed rule sets are not allowed over MCP; use 'inline' or 'http' (or manage file rule sets in the desktop app)",
        ));
    }
    if source != "inline" && source != "http" {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "ruleset source must be 'inline' or 'http'",
        ));
    }
    let validated_url = if source == "http" {
        let raw_url = input.url.as_deref().map(str::trim).unwrap_or_default();
        if raw_url.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "http ruleset requires a public HTTP(S) url",
            ));
        }
        if raw_url.contains("[REDACTED") {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "ruleset url contains a redaction placeholder; provide the real public HTTP(S) URL",
            ));
        }
        let parsed =
            crate::mcp::security::validate_mcp_public_http_url(raw_url, false, "ruleset url")?;
        Some(parsed.to_string())
    } else {
        if input
            .url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "inline ruleset must not specify url",
            ));
        }
        None
    };

    let paths = backend.profiles.paths();
    let previous_custom = crate::config::rulesets::load_custom(&paths)?;
    let trimmed_id = input.id.trim().to_owned();
    if crate::config::rulesets::builtin_ids()?.contains(&trimmed_id) {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!("cannot overwrite built-in ruleset '{trimmed_id}'"),
        ));
    }
    let existing = previous_custom.iter().find(|r| r.id == trimmed_id);
    if existing.is_some_and(|r| r.source == "file") {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!(
                "cannot overwrite desktop file-backed ruleset '{trimmed_id}' over MCP"
            ),
        ));
    }
    let created = existing.is_none();

    let candidate = crate::domain::RuleSet {
        id: trimmed_id.clone(),
        name: input.name,
        category: input.category.unwrap_or_else(|| "custom".into()),
        source,
        behavior: input.behavior,
        format: input.format,
        url: validated_url,
        path: None,
        payload: input.payload.unwrap_or_default(),
        interval: input.interval,
        builtin: false,
    };
    crate::config::rulesets::upsert(&paths, candidate)?;
    let updated_custom = crate::config::rulesets::load_custom(&paths)?;
    let saved = updated_custom
        .iter()
        .find(|r| r.id == trimmed_id)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("saved ruleset '{trimmed_id}' could not be reloaded"),
            )
        })?;
    let after_fingerprint = compute_rulesets_fingerprint(backend)?;
    let action = if created { "Created" } else { "Updated" };
    let item = redact_ruleset_for_mcp(backend, saved);
    let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "rulesets",
        item.id.clone(),
        format!("{action} custom ruleset '{}' ({})", item.name, item.id),
        after_fingerprint,
        McpUndoPayload::RuleSets {
            previous_custom_rulesets: previous_custom,
        },
    );
    let summary = format!("{action} custom ruleset '{}' ({})", item.name, item.id);
    Ok(McpRuleSetUpsertOutput {
        created,
        ruleset: item,
        undo_snapshot_id,
        summary,
    })
}

fn handle_ruleset_delete(
    backend: &mut Backend,
    auth: &AuthContext,
    id: &str,
    confirmed: bool,
) -> Result<McpRuleSetDeleteOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let trimmed_id = id.trim();
    if crate::config::rulesets::builtin_ids()?.contains(trimmed_id) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("built-in ruleset '{trimmed_id}' cannot be deleted"),
        ));
    }
    let paths = backend.profiles.paths();
    let previous_custom = crate::config::rulesets::load_custom(&paths)?;
    let existing = previous_custom
        .iter()
        .find(|r| r.id == trimmed_id)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("ruleset '{trimmed_id}' not found"),
            )
        })?
        .clone();
    if existing.source == "file" {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!(
                "desktop file-backed ruleset '{trimmed_id}' cannot be deleted over MCP"
            ),
        ));
    }
    let sensitive = backend.sensitive_values();
    let refs = sensitive_refs(&sensitive);
    let redact = text_redactor(backend, &refs);
    let redacted_name = redact(&existing.name);
    let (references_map, unreadable) = backend.rule_set_references();
    if !unreadable.is_empty() {
        let redacted_unreadable: Vec<String> = unreadable.iter().map(|u| redact(u)).collect();
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!(
                "Cannot verify rule set references: unreadable composed recipe(s): {}",
                redacted_unreadable.join(", ")
            ),
        ));
    }
    if let Some(raw_refs) = references_map.get(&existing.id)
        && !raw_refs.is_empty()
    {
        let redacted_refs: Vec<String> = raw_refs.iter().map(|r| redact(r)).collect();
        return Ok(McpRuleSetDeleteOutput {
            deleted: false,
            needs_confirmation: false,
            blocked_by_references: true,
            id: existing.id.clone(),
            name: redacted_name.clone(),
            references: redacted_refs.clone(),
            impact_warning: None,
            undo_snapshot_id: None,
            summary: format!(
                "Blocked deletion of ruleset '{}' ({}): referenced by composed profile(s): {}",
                redacted_name,
                existing.id,
                redacted_refs.join(", ")
            ),
        });
    }
    if !confirmed {
        return Ok(McpRuleSetDeleteOutput {
            deleted: false,
            needs_confirmation: true,
            blocked_by_references: false,
            id: existing.id.clone(),
            name: redacted_name.clone(),
            references: Vec::new(),
            impact_warning: Some(format!(
                "Will delete custom ruleset '{}' ({}) from config/rulesets.json. Confirm with the user and re-call with confirmed: true.",
                redacted_name, existing.id
            )),
            undo_snapshot_id: None,
            summary: format!(
                "Confirmation required before deleting ruleset '{}' ({})",
                redacted_name, existing.id
            ),
        });
    }
    crate::config::rulesets::delete(&paths, &existing.id)?;
    let after_fingerprint = compute_rulesets_fingerprint(backend)?;
    let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "rulesets",
        existing.id.clone(),
        format!("Deleted custom ruleset '{}' ({})", redacted_name, existing.id),
        after_fingerprint,
        McpUndoPayload::RuleSets {
            previous_custom_rulesets: previous_custom,
        },
    );
    Ok(McpRuleSetDeleteOutput {
        deleted: true,
        needs_confirmation: false,
        blocked_by_references: false,
        id: existing.id.clone(),
        name: redacted_name.clone(),
        references: Vec::new(),
        impact_warning: None,
        undo_snapshot_id,
        summary: format!("Deleted custom ruleset '{}' ({})", redacted_name, existing.id),
    })
}

fn handle_node_delete(
    backend: &mut Backend,
    auth: &AuthContext,
    node_id: &str,
    expected_revision: Option<u64>,
    confirmed: bool,
) -> Result<McpNodeDeleteOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let revision = backend.profiles.nodes().revision();
    if let Some(expected) = expected_revision
        && expected != revision
    {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!("nodes.json revision mismatch: expected {expected}, actual {revision}"),
        ));
    }

    let record = backend
        .profiles
        .nodes()
        .get(node_id)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("manual node '{node_id}' not found"),
            )
        })?
        .clone();
    let effective_name = record.effective_name();

    let references =
        to_mcp_node_references(backend.profiles.find_detailed_node_references(node_id));
    let affected_composed_profiles = find_composed_profiles_referencing_node(backend, node_id);
    if !references.is_empty() {
        let count = references.len();
        return Ok(McpNodeDeleteOutput {
            deleted: false,
            blocked_by_references: true,
            needs_confirmation: false,
            node_id: node_id.to_owned(),
            effective_name: effective_name.clone(),
            revision,
            references,
            affected_composed_profiles,
            suggested_action: Some(format!(
                "Call verge_node_set_hidden with node_id='{node_id}' and hidden=true to hide this node without breaking pipeline references, or remove the {count} referencing pipeline step(s) first."
            )),
            impact_warning: None,
            undo_snapshot_id: None,
            summary: format!(
                "Blocked deletion of manual node '{effective_name}' ({node_id}): referenced by {count} pipeline step(s); use verge_node_set_hidden instead"
            ),
        });
    }

    if !confirmed {
        let composed_hint = if affected_composed_profiles.is_empty() {
            String::new()
        } else {
            format!(
                " Note: referenced by composed profile recipe(s) [{}]; existing source.yaml snapshots keep their deep copy, but future regeneration will skip or fail on this missing node.",
                affected_composed_profiles.join(", ")
            )
        };
        return Ok(McpNodeDeleteOutput {
            deleted: false,
            blocked_by_references: false,
            needs_confirmation: true,
            node_id: node_id.to_owned(),
            effective_name: effective_name.clone(),
            revision,
            references: Vec::new(),
            affected_composed_profiles,
            suggested_action: None,
            impact_warning: Some(format!(
                "Will delete manual node '{effective_name}' ({node_id}) from profiles/nodes.json.{composed_hint} Confirm with the user and re-call with confirmed: true (or use verge_node_set_hidden to hide it instead)."
            )),
            undo_snapshot_id: None,
            summary: format!(
                "Confirmation required before deleting manual node '{effective_name}' ({node_id})"
            ),
        });
    }

    let previous_snapshot = backend.profiles.nodes().snapshot_file();
    backend
        .profiles
        .delete_manual_node(node_id, expected_revision)?;
    let new_revision = backend.profiles.nodes().revision();
    let after_fingerprint = compute_node_pool_fingerprint(backend);
    let undo_snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
        "node_pool",
        node_id.to_owned(),
        format!("Deleted manual node '{effective_name}' ({node_id})"),
        after_fingerprint,
        McpUndoPayload::NodePool {
            previous_nodes: previous_snapshot.nodes,
            previous_hidden_refs: previous_snapshot.hidden_refs,
        },
    );

    Ok(McpNodeDeleteOutput {
        deleted: true,
        blocked_by_references: false,
        needs_confirmation: false,
        node_id: node_id.to_owned(),
        effective_name: effective_name.clone(),
        revision: new_revision,
        references: Vec::new(),
        affected_composed_profiles,
        suggested_action: None,
        impact_warning: None,
        undo_snapshot_id,
        summary: format!(
            "Deleted manual node '{effective_name}' ({node_id}) (revision {new_revision})"
        ),
    })
}

const MAX_NODE_PROBE_BATCH: usize = 24;
const MAX_ROUTE_CHAIN_DEPTH: usize = 64;
const MIN_NODE_PROBE_TIMEOUT_SECS: u64 = 5;
const MAX_NODE_PROBE_TIMEOUT_SECS: u64 = 30;
const DEFAULT_NODE_PROBE_TIMEOUT_SECS: u64 = 15;

#[derive(Clone, Debug)]
pub(super) struct PreparedProbeTarget {
    pub(super) node_ref: String,
    pub(super) node_id: String,
    pub(super) name: String,
    pub(super) dialers: Vec<String>,
    /// 16 lowercase hex SHA-256 route revision over target + ordered dialers
    /// connection parameters (rename-invariant).
    pub(super) node_revision: String,
    pub(super) spec: crate::mihomo::probe::ProbeTargetSpec,
}

pub(super) struct PreparedNodeProbeBatch {
    pub(super) timeout_secs: u64,
    pub(super) targets: Vec<PreparedProbeTarget>,
}

enum RawProbeTarget {
    ManualId(String),
    Subscription {
        profile_id: ProfileId,
        selector: String,
    },
}

fn provider_probe_rejected_error(raw: &str) -> AppError {
    AppError::new(
        ErrorCode::ValidationFailed,
        format!(
            "cannot probe provider node '{raw}': Provider nodes are strictly read-only runtime views and do not store local credentials for isolated ephemeral probing; use Mihomo provider delay tests instead"
        ),
    )
}

pub(super) fn ip_provider_kind_label(kind: crate::domain::IpProviderKind) -> &'static str {
    match kind {
        crate::domain::IpProviderKind::Auto => "auto",
        crate::domain::IpProviderKind::Cloudflare => "cloudflare",
        crate::domain::IpProviderKind::IpSb => "ipsb",
        crate::domain::IpProviderKind::IpInfo => "ipinfo",
        crate::domain::IpProviderKind::IpApiCo => "ipapi_co",
        crate::domain::IpProviderKind::Ipify => "ipify",
        crate::domain::IpProviderKind::Custom => "custom",
    }
}

fn to_mcp_ip_observation(obs: &crate::config::IpFamilyObservation) -> McpIpFamilyObservation {
    McpIpFamilyObservation {
        ip: obs.ip.clone(),
        country: obs.country.clone(),
        country_code: obs.country_code.clone(),
        region: obs.region.clone(),
        city: obs.city.clone(),
        asn: obs.asn.clone(),
        org: obs.org.clone(),
        ip_type: obs.ip_type.clone(),
        probed_at: obs.probed_at,
        provider_id: obs.provider_id.clone(),
    }
}

fn to_mcp_node_metrics(
    entry: &crate::config::NodeMetricsEntry,
    revision_stale: bool,
) -> McpNodeMetricsSummary {
    McpNodeMetricsSummary {
        dialers: entry.dialers.clone(),
        revision: entry.revision.clone(),
        ipv4: entry.ipv4.as_ref().map(to_mcp_ip_observation),
        ipv6: entry.ipv6.as_ref().map(to_mcp_ip_observation),
        delay_ms: entry.delay_ms,
        probed_at: entry.probed_at,
        revision_stale,
    }
}

fn extract_dialer_name(map: &serde_yaml::Mapping) -> Option<String> {
    map.get(serde_yaml::Value::String("dialer-proxy".to_owned()))
        .or_else(|| map.get(serde_yaml::Value::String("dialer_proxy".to_owned())))
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn remove_dialer_keys(map: &mut serde_yaml::Mapping) {
    map.remove(serde_yaml::Value::String("dialer-proxy".to_owned()));
    map.remove(serde_yaml::Value::String("dialer_proxy".to_owned()));
}

fn is_reserved_probe_proxy_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_uppercase().as_str(),
        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE" | "GLOBAL"
    )
}

fn validate_probeable_proxy_type(map: &serde_yaml::Mapping, label: &str) -> Result<(), AppError> {
    if let Some(kind) = map
        .get(serde_yaml::Value::String("type".to_owned()))
        .and_then(serde_yaml::Value::as_str)
        && matches!(
            kind.trim().to_ascii_lowercase().as_str(),
            "direct" | "reject" | "reject-drop"
        )
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("cannot probe non-proxy adapter '{label}' of type '{kind}'"),
        ));
    }
    Ok(())
}

fn allocate_route_hop_name(
    raw_name: &str,
    hop_id: &str,
    used: &mut std::collections::HashSet<String>,
) -> String {
    let short_id: String = hop_id
        .chars()
        .take(crate::config::nodes::NODE_ID_LEN)
        .collect();
    let trimmed = raw_name.trim();
    let base = if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || is_reserved_probe_proxy_name(trimmed)
    {
        format!("node#{short_id}")
    } else {
        trimmed.to_owned()
    };
    if used.insert(base.clone()) {
        return base;
    }
    let aliased = format!("{base}#{short_id}");
    if used.insert(aliased.clone()) {
        return aliased;
    }
    for suffix in 2usize.. {
        let candidate = format!("{base}#{short_id}#{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("unbounded suffix iterator always yields a unique proxy name")
}

fn normalize_pool_node_id(raw: &str, label: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{label} must be non-empty and free of control characters"),
        ));
    }
    if trimmed.to_ascii_lowercase().starts_with("provider:") {
        return Err(provider_probe_rejected_error(trimmed));
    }
    if let Some(id) = trimmed.strip_prefix("manual:") {
        let id = id.trim();
        if id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("{label} must include a non-empty manual node ID"),
            ));
        }
        return Ok(id.to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("sub:") {
        let Some((pid, id)) = rest.split_once(':') else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("invalid subscription reference '{trimmed}' in {label}"),
            ));
        };
        let id = id.trim();
        if pid.trim().is_empty() || id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("invalid subscription reference '{trimmed}' in {label}"),
            ));
        }
        return Ok(id.to_owned());
    }
    Ok(trimmed.to_owned())
}

fn resolve_subscription_native_dialers(
    entry: &crate::config::SubscriptionNodeEntry,
    sub_entries: &[crate::config::SubscriptionNodeEntry],
    by_profile_and_name: &std::collections::HashMap<&str, std::collections::HashMap<&str, usize>>,
) -> Option<Vec<String>> {
    let mut current_map = entry.proxy.as_mapping()?;
    let mut next_dialer = extract_dialer_name(current_map);
    if next_dialer.is_none() {
        return Some(Vec::new());
    }
    let profile_map = by_profile_and_name.get(entry.profile_id.as_str())?;
    let mut visited = std::collections::HashSet::new();
    visited.insert(entry.name.clone());
    let mut reversed_ids = Vec::new();
    while let Some(dialer_name) = next_dialer {
        if reversed_ids.len() + 1 >= MAX_ROUTE_CHAIN_DEPTH || !visited.insert(dialer_name.clone()) {
            return None;
        }
        let &ancestor_idx = profile_map.get(dialer_name.as_str())?;
        let ancestor = &sub_entries[ancestor_idx];
        reversed_ids.push(ancestor.node_id.clone());
        current_map = ancestor.proxy.as_mapping()?;
        next_dialer = extract_dialer_name(current_map);
    }
    reversed_ids.reverse();
    Some(reversed_ids)
}

fn is_metric_stale(
    entry: &crate::config::NodeMetricsEntry,
    target_fp: &str,
    native_dialer: Option<&str>,
    expected_sub_dialers: Option<&[String]>,
    node_meta_by_id: &std::collections::HashMap<String, (String, String)>,
) -> bool {
    if let Some(expected_dialers) = expected_sub_dialers {
        if entry.dialers.as_slice() != expected_dialers {
            return true;
        }
    } else if let Some(dialer_name) = native_dialer {
        let last_matches = entry
            .dialers
            .last()
            .and_then(|id| node_meta_by_id.get(id.as_str()))
            .is_some_and(|(name, _)| name == dialer_name);
        if !last_matches {
            return true;
        }
    }
    let mut dialer_fps = Vec::with_capacity(entry.dialers.len());
    for dialer_id in &entry.dialers {
        let Some((_, fp)) = node_meta_by_id.get(dialer_id.as_str()) else {
            return true;
        };
        dialer_fps.push(fp.as_str());
    }
    let expected_rev = crate::config::compute_route_revision_from_fps(target_fp, &dialer_fps);
    entry.is_revision_stale(&expected_rev)
}

pub(super) fn prepare_route_from_pool(
    pool: &std::collections::HashMap<String, serde_yaml::Mapping>,
    node_id: &str,
    node_ref: String,
    dialers: &[String],
) -> Result<PreparedProbeTarget, AppError> {
    let target_id = normalize_pool_node_id(node_id, "node_id")?;
    let mut normalized_dialers = Vec::with_capacity(dialers.len());
    for raw_dialer in dialers {
        normalized_dialers.push(normalize_pool_node_id(raw_dialer, "dialers")?);
    }
    if normalized_dialers.len() + 1 > MAX_ROUTE_CHAIN_DEPTH {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("dialer chain exceeds maximum depth of {MAX_ROUTE_CHAIN_DEPTH}"),
        ));
    }

    let mut seen_ids = std::collections::HashSet::with_capacity(normalized_dialers.len() + 1);
    seen_ids.insert(target_id.clone());
    for dialer_id in &normalized_dialers {
        if dialer_id == &target_id {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("dialer chain cannot reference target node '{target_id}'"),
            ));
        }
        if !seen_ids.insert(dialer_id.clone()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("duplicate dialer node '{dialer_id}' in dialer chain"),
            ));
        }
    }

    let target_raw = pool.get(&target_id).ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("node '{target_id}' not found in node pool"),
        )
    })?;
    let mut dialer_raws = Vec::with_capacity(normalized_dialers.len());
    for dialer_id in &normalized_dialers {
        let dialer_map = pool.get(dialer_id).ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("dialer node '{dialer_id}' not found in node pool"),
            )
        })?;
        validate_probeable_proxy_type(dialer_map, dialer_id)?;
        dialer_raws.push(dialer_map);
    }
    validate_probeable_proxy_type(target_raw, &target_id)?;

    let revision = crate::config::compute_route_revision(target_raw, &dialer_raws);

    let mut used_names = std::collections::HashSet::with_capacity(normalized_dialers.len() + 1);
    let mut hops_entry_first = Vec::with_capacity(normalized_dialers.len() + 1);
    let mut prev_hop_name: Option<String> = None;

    for (dialer_id, dialer_raw) in normalized_dialers.iter().zip(dialer_raws.iter()) {
        let mut hop_map = (*dialer_raw).clone();
        remove_dialer_keys(&mut hop_map);
        let raw_name = hop_map
            .get(serde_yaml::Value::String("name".to_owned()))
            .and_then(serde_yaml::Value::as_str)
            .unwrap_or(dialer_id.as_str());
        let hop_name = allocate_route_hop_name(raw_name, dialer_id, &mut used_names);
        hop_map.insert(
            serde_yaml::Value::String("name".to_owned()),
            serde_yaml::Value::String(hop_name.clone()),
        );
        if let Some(prev) = &prev_hop_name {
            hop_map.insert(
                serde_yaml::Value::String("dialer-proxy".to_owned()),
                serde_yaml::Value::String(prev.clone()),
            );
        }
        prev_hop_name = Some(hop_name);
        hops_entry_first.push(hop_map);
    }

    let mut target_map = target_raw.clone();
    remove_dialer_keys(&mut target_map);
    let display_name = target_map
        .get(serde_yaml::Value::String("name".to_owned()))
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(target_id.as_str())
        .to_owned();
    let target_proxy_name = allocate_route_hop_name(&display_name, &target_id, &mut used_names);
    target_map.insert(
        serde_yaml::Value::String("name".to_owned()),
        serde_yaml::Value::String(target_proxy_name.clone()),
    );
    if let Some(prev) = &prev_hop_name {
        target_map.insert(
            serde_yaml::Value::String("dialer-proxy".to_owned()),
            serde_yaml::Value::String(prev.clone()),
        );
    }
    hops_entry_first.push(target_map);
    hops_entry_first.reverse();

    let spec_id = if normalized_dialers.is_empty() {
        node_ref.clone()
    } else {
        format!("{node_ref}@{}", normalized_dialers.join(">"))
    };

    Ok(PreparedProbeTarget {
        spec: crate::mihomo::probe::ProbeTargetSpec {
            id: spec_id,
            target_proxy_name,
            proxies: hops_entry_first,
            dns: None,
        },
        node_ref,
        node_id: target_id,
        name: display_name,
        dialers: normalized_dialers,
        node_revision: revision,
    })
}

fn extract_chain_with_group_hint(
    target_proxy: &serde_yaml::Mapping,
    source_proxies: &BTreeMap<String, serde_yaml::Mapping>,
    proxy_groups: &std::collections::HashSet<String>,
) -> Result<Vec<serde_yaml::Mapping>, AppError> {
    crate::mihomo::probe::extract_proxy_chain_closure(target_proxy, source_proxies).map_err(|err| {
        if err.code == ErrorCode::ValidationFailed
            && let Some(dialer) = extract_dialer_name(target_proxy)
            && proxy_groups.contains(&dialer)
        {
            return AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "dialer-proxy '{dialer}' references a proxy group rather than a concrete proxy; ephemeral isolated probing only resolves concrete proxy chains"
                ),
            );
        }
        err
    })
}

fn active_dns_override_yaml(profiles: &crate::config::FileProfileStore) -> Option<&str> {
    profiles
        .network_override_ref()
        .filter(|settings| settings.dns_override)
        .map(|settings| settings.dns_yaml.as_str())
}

fn resolve_profile_probe_dns(
    profiles: &crate::config::FileProfileStore,
    profile_id: &ProfileId,
) -> Option<crate::mihomo::probe::ProbeDnsConfig> {
    let mut dns = profiles
        .yaml(profile_id)
        .ok()
        .map(|raw| crate::mihomo::probe::extract_probe_dns_config(&raw))
        .unwrap_or_default();
    if let Some(override_yaml) = active_dns_override_yaml(profiles) {
        dns = dns.with_dns_override(override_yaml);
    }
    (!dns.is_empty()).then_some(dns)
}

pub(super) struct ProbeDnsResolver<'a> {
    profiles: &'a crate::config::FileProfileStore,
    sub_index: Option<crate::config::SubscriptionNodeIndex>,
    profile_dns_cache: BTreeMap<String, Option<crate::mihomo::probe::ProbeDnsConfig>>,
}

impl<'a> ProbeDnsResolver<'a> {
    pub(super) fn new(profiles: &'a crate::config::FileProfileStore) -> Self {
        Self {
            profiles,
            sub_index: None,
            profile_dns_cache: BTreeMap::new(),
        }
    }

    fn dns_for_profile(&mut self, pid: &ProfileId) -> Option<crate::mihomo::probe::ProbeDnsConfig> {
        self.profile_dns_cache
            .entry(pid.as_str().to_owned())
            .or_insert_with(|| resolve_profile_probe_dns(self.profiles, pid))
            .clone()
    }

    fn profile_for_pool_id(&mut self, raw: &str) -> Option<ProfileId> {
        let trimmed = raw.trim();
        if trimmed.starts_with("manual:") {
            return None;
        }
        if let Some(rest) = trimmed.strip_prefix("sub:") {
            let (pid, _) = rest.split_once(':')?;
            return ProfileId::parse(pid.trim()).ok();
        }
        if self.profiles.nodes().get(trimmed).is_some() {
            return None;
        }
        let index = self
            .sub_index
            .get_or_insert_with(|| crate::config::SubscriptionNodeIndex::build(self.profiles));
        index.profile_for_node(trimmed)
    }

    fn resolve_manual_dns(
        &mut self,
        explicit_profile_id: Option<&ProfileId>,
    ) -> Option<crate::mihomo::probe::ProbeDnsConfig> {
        if let Some(pid) = explicit_profile_id.or_else(|| self.profiles.selected()) {
            return self.dns_for_profile(pid);
        }
        if let Some(override_yaml) = active_dns_override_yaml(self.profiles) {
            let dns =
                crate::mihomo::probe::ProbeDnsConfig::default().with_dns_override(override_yaml);
            return (!dns.is_empty()).then_some(dns);
        }
        None
    }

    pub(super) fn resolve_route_dns(
        &mut self,
        target_profile_hint: Option<&ProfileId>,
        target_node_id: &str,
        dialers: &[String],
        explicit_profile_id: Option<&ProfileId>,
    ) -> Option<crate::mihomo::probe::ProbeDnsConfig> {
        // 1. Always determine the target node's own inherited DNS first:
        //    - subscription target -> its source profile (+ global dns_override)
        //    - manual target -> explicit `profile_id` -> active profile -> global dns_override -> baseline
        let mut merged_profiles: Vec<ProfileId> = Vec::new();
        let mut merged: Option<crate::mihomo::probe::ProbeDnsConfig> =
            if let Some(pid) = target_profile_hint {
                merged_profiles.push(pid.clone());
                self.dns_for_profile(pid)
            } else if let Some(pid) = self.profile_for_pool_id(target_node_id) {
                merged_profiles.push(pid.clone());
                self.dns_for_profile(&pid)
            } else {
                if let Some(pid) = explicit_profile_id.or_else(|| self.profiles.selected()) {
                    merged_profiles.push(pid.clone());
                }
                self.resolve_manual_dns(explicit_profile_id)
            };

        // 2. Supplement (never drop target DNS) with any subscription dialers'
        //    profile DNS so relay hops can also resolve their server domains.
        for dialer in dialers {
            if let Some(dialer_pid) = self.profile_for_pool_id(dialer) {
                if merged_profiles
                    .iter()
                    .any(|existing| existing == &dialer_pid)
                {
                    continue;
                }
                merged_profiles.push(dialer_pid.clone());
                if let Some(dialer_dns) = self.dns_for_profile(&dialer_pid) {
                    merged = Some(match merged {
                        None => dialer_dns,
                        Some(existing) => existing.merge_with(&dialer_dns),
                    });
                }
            }
        }
        merged
    }
}

struct CachedSourceProxies {
    indexed: BTreeMap<String, serde_yaml::Mapping>,
    name_by_id: std::collections::HashMap<String, String>,
    id_by_name: BTreeMap<String, String>,
    groups: std::collections::HashSet<String>,
    dns: Option<crate::mihomo::probe::ProbeDnsConfig>,
}

impl CachedSourceProxies {
    fn load(profiles: &crate::config::FileProfileStore, id: &ProfileId) -> Result<Self, AppError> {
        let (mappings, groups) = profiles.source_proxies_for_probe(id)?;
        let indexed = crate::mihomo::probe::index_proxies_by_name(&mappings)?;
        let id_by_name = profiles
            .profile_lock(id)?
            .ok_or_else(|| {
                AppError::new(ErrorCode::StorageFailed, "Missing subscription node IDs")
            })?
            .node_ids;
        let name_by_id = id_by_name
            .iter()
            .map(|(name, id)| (id.clone(), name.clone()))
            .collect();
        let dns = resolve_profile_probe_dns(profiles, id);
        Ok(Self {
            indexed,
            name_by_id,
            id_by_name,
            groups,
            dns,
        })
    }

    fn resolve_selector(
        &self,
        profile_id: &ProfileId,
        selector: &str,
    ) -> Result<(String, String), AppError> {
        let name = self.name_by_id.get(selector).ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!(
                    "subscription node '{selector}' not found in profile '{}'",
                    profile_id.as_str()
                ),
            )
        })?;
        Ok((selector.to_owned(), name.clone()))
    }
}

struct CompiledContext {
    profile_id: ProfileId,
    compiled: crate::config::CompiledProbeProxies,
    runtime_name_to_id: std::collections::HashMap<String, String>,
    unique_fp_to_id: std::collections::HashMap<String, Option<String>>,
}

impl CompiledContext {
    fn build(
        profiles: &crate::config::FileProfileStore,
        profile_id: ProfileId,
        compiled: crate::config::CompiledProbeProxies,
        source_cache: &mut BTreeMap<String, Result<CachedSourceProxies, AppError>>,
    ) -> Self {
        let mut runtime_name_to_id =
            std::collections::HashMap::with_capacity(compiled.registry.node_ids.len());
        for (node_id, runtime_name) in &compiled.registry.node_ids {
            runtime_name_to_id.insert(runtime_name.clone(), node_id.clone());
        }
        let mut unique_fp_to_id: std::collections::HashMap<String, Option<String>> =
            std::collections::HashMap::new();
        for record in profiles.nodes().list() {
            unique_fp_to_id
                .entry(record.content_fp.clone())
                .and_modify(|slot| *slot = None)
                .or_insert_with(|| Some(record.node_id.clone()));
        }
        if let Ok(cached) = source_cache
            .entry(profile_id.as_str().to_owned())
            .or_insert_with(|| CachedSourceProxies::load(profiles, &profile_id))
            .as_ref()
        {
            for (name, node_id) in &cached.id_by_name {
                runtime_name_to_id
                    .entry(name.clone())
                    .or_insert_with(|| node_id.clone());
                if let Some(proxy) = cached.indexed.get(name) {
                    let fp = crate::config::compute_proxy_content_fingerprint(proxy);
                    unique_fp_to_id
                        .entry(fp)
                        .and_modify(|slot| *slot = None)
                        .or_insert_with(|| Some(node_id.clone()));
                }
            }
        }
        Self {
            profile_id,
            compiled,
            runtime_name_to_id,
            unique_fp_to_id,
        }
    }

    fn resolve_ancestor_id(&self, ancestor: &serde_yaml::Mapping) -> Result<String, AppError> {
        let name = ancestor
            .get(serde_yaml::Value::String("name".to_owned()))
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if let Some(id) = self.runtime_name_to_id.get(name) {
            return Ok(id.clone());
        }
        let fp = crate::config::compute_proxy_content_fingerprint(ancestor);
        if let Some(Some(id)) = self.unique_fp_to_id.get(&fp) {
            return Ok(id.clone());
        }
        Err(AppError::new(
            ErrorCode::Conflict,
            format!(
                "Cannot identify relay '{name}' in profile '{}'. Choose relay IDs explicitly.",
                self.profile_id.as_str()
            ),
        ))
    }
}

fn resolve_probe_target(
    profiles: &crate::config::FileProfileStore,
    raw_target: RawProbeTarget,
    context_profile: Option<&CompiledContext>,
    source_cache: &mut BTreeMap<String, Result<CachedSourceProxies, AppError>>,
    dns_resolver: &mut ProbeDnsResolver<'_>,
) -> Result<PreparedProbeTarget, AppError> {
    Ok(match raw_target {
        RawProbeTarget::ManualId(node_id) => {
            let record = profiles.nodes().get(&node_id).ok_or_else(|| {
                AppError::new(
                    ErrorCode::NotFound,
                    format!("manual node '{node_id}' not found"),
                )
            })?;
            let node_ref = format!("manual:{}", record.node_id);
            let display_name = record.effective_name();

            let (target_proxy_name, closure, dialers) = if let Some(ctx) = context_profile
                && let Some(runtime_name) = ctx.compiled.registry.node_ids.get(&record.node_id)
                && let Some(compiled_proxy) = ctx.compiled.proxies.get(runtime_name)
            {
                let closure = extract_chain_with_group_hint(
                    compiled_proxy,
                    &ctx.compiled.proxies,
                    &ctx.compiled.groups,
                )?;
                let dialers = closure[1..]
                    .iter()
                    .rev()
                    .map(|ancestor| ctx.resolve_ancestor_id(ancestor))
                    .collect::<Result<Vec<_>, _>>()?;
                (runtime_name.clone(), closure, dialers)
            } else {
                let mut proxy_map = record.proxy_mapping().cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!("manual node '{node_id}' has non-mapping proxy definition"),
                    )
                })?;
                proxy_map.insert(
                    serde_yaml::Value::String("name".to_owned()),
                    serde_yaml::Value::String(display_name.clone()),
                );
                let dialer = extract_dialer_name(&proxy_map);
                let (closure, dialers) = match (context_profile, dialer) {
                    (Some(ctx), Some(_)) => {
                        let closure = extract_chain_with_group_hint(
                            &proxy_map,
                            &ctx.compiled.proxies,
                            &ctx.compiled.groups,
                        )?;
                        let dialers = closure[1..]
                            .iter()
                            .rev()
                            .map(|ancestor| ctx.resolve_ancestor_id(ancestor))
                            .collect::<Result<Vec<_>, _>>()?;
                        (closure, dialers)
                    }
                    (None, Some(dialer_name)) => {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "manual node '{node_id}' specifies dialer-proxy '{dialer_name}'; pass 'profile_id' or explicit 'dialers' to resolve its dialer chain"
                            ),
                        ));
                    }
                    (_, None) => (vec![proxy_map], Vec::new()),
                };
                (display_name.clone(), closure, dialers)
            };

            let dialer_refs: Vec<&serde_yaml::Mapping> = closure[1..].iter().rev().collect();
            let revision = crate::config::compute_route_revision(&closure[0], &dialer_refs);
            let spec_id = if dialers.is_empty() {
                node_ref.clone()
            } else {
                format!("{node_ref}@{}", dialers.join(">"))
            };
            let dns = dns_resolver.resolve_manual_dns(context_profile.map(|ctx| &ctx.profile_id));
            PreparedProbeTarget {
                spec: crate::mihomo::probe::ProbeTargetSpec {
                    id: spec_id,
                    target_proxy_name,
                    proxies: closure,
                    dns,
                },
                node_ref,
                node_id: record.node_id.clone(),
                name: display_name,
                dialers,
                node_revision: revision,
            }
        }
        RawProbeTarget::Subscription {
            profile_id,
            selector,
        } => {
            let cached = source_cache
                .entry(profile_id.as_str().to_owned())
                .or_insert_with(|| CachedSourceProxies::load(profiles, &profile_id))
                .as_ref()
                .map_err(Clone::clone)?;
            let (target_node_id, target_proxy_name) =
                cached.resolve_selector(&profile_id, &selector)?;
            let target_map = cached.indexed.get(&target_proxy_name).ok_or_else(|| {
                AppError::new(
                    ErrorCode::NotFound,
                    format!(
                        "subscription node '{target_proxy_name}' not found in profile '{}'",
                        profile_id.as_str()
                    ),
                )
            })?;
            let node_ref =
                crate::config::subscription_node_ref(profile_id.as_str(), &target_node_id);
            let closure =
                extract_chain_with_group_hint(target_map, &cached.indexed, &cached.groups)?;
            let dialer_refs: Vec<&serde_yaml::Mapping> = closure[1..].iter().rev().collect();
            let dialers: Vec<String> = dialer_refs
                .iter()
                .map(|ancestor| {
                    let ancestor_name = ancestor
                        .get(serde_yaml::Value::String("name".to_owned()))
                        .and_then(serde_yaml::Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default();
                    cached
                        .id_by_name
                        .get(ancestor_name)
                        .cloned()
                        .ok_or_else(|| {
                            AppError::new(
                                ErrorCode::NotFound,
                                format!("Missing ID for relay '{ancestor_name}'"),
                            )
                        })
                })
                .collect::<Result<_, _>>()?;
            let revision = crate::config::compute_route_revision(&closure[0], &dialer_refs);
            let spec_id = if dialers.is_empty() {
                node_ref.clone()
            } else {
                format!("{node_ref}@{}", dialers.join(">"))
            };

            PreparedProbeTarget {
                spec: crate::mihomo::probe::ProbeTargetSpec {
                    id: spec_id,
                    target_proxy_name: target_proxy_name.clone(),
                    proxies: closure,
                    dns: cached.dns.clone(),
                },
                node_ref,
                node_id: target_node_id,
                name: target_proxy_name.trim().to_owned(),
                dialers,
                node_revision: revision,
            }
        }
    })
}

pub(super) fn prepare_node_probe_batch(
    profiles: &crate::config::FileProfileStore,
    input: &McpNodeProbeIpInput,
) -> Result<PreparedNodeProbeBatch, AppError> {
    let count =
        input.node_ids.as_ref().map_or(0, Vec::len) + input.node_refs.as_ref().map_or(0, Vec::len);
    if count > MAX_NODE_PROBE_BATCH {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "batch size {count} exceeds the maximum of {MAX_NODE_PROBE_BATCH} targets per verge_node_probe_ip call"
            ),
        ));
    }
    let mut raw_targets = Vec::new();
    if let Some(ids) = &input.node_ids {
        let mut sources = None;
        for raw in ids {
            let id = normalize_pool_node_id(raw, "node_ids")?;
            if profiles.nodes().get(&id).is_some() {
                raw_targets.push(RawProbeTarget::ManualId(id));
            } else {
                let index = sources
                    .get_or_insert_with(|| crate::config::SubscriptionNodeIndex::build(profiles));
                let profile_id = index.profile_for_node(&id).ok_or_else(|| {
                    AppError::new(ErrorCode::NotFound, format!("Node '{id}' not found"))
                })?;
                raw_targets.push(RawProbeTarget::Subscription {
                    profile_id,
                    selector: id,
                });
            }
        }
    }
    if let Some(refs) = &input.node_refs {
        for raw in refs {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "node_refs must not contain empty values",
                ));
            }
            if trimmed.to_ascii_lowercase().starts_with("provider:") {
                return Err(provider_probe_rejected_error(trimmed));
            }
            if let Some(id) = trimmed.strip_prefix("manual:") {
                let id = id.trim();
                if id.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "manual node_ref must include a non-empty node_id",
                    ));
                }
                raw_targets.push(RawProbeTarget::ManualId(id.to_owned()));
            } else if let Some(rest) = trimmed.strip_prefix("sub:") {
                let Some((pid_raw, selector)) = rest.split_once(':') else {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "invalid subscription node_ref '{trimmed}'; expected 'sub:<profile_id>:<id>'"
                        ),
                    ));
                };
                let selector = selector.trim();
                if pid_raw.trim().is_empty() || selector.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "invalid subscription node_ref '{trimmed}'; expected 'sub:<profile_id>:<id>'"
                        ),
                    ));
                }
                let profile_id = ProfileId::parse(pid_raw.trim())?;
                raw_targets.push(RawProbeTarget::Subscription {
                    profile_id,
                    selector: selector.to_owned(),
                });
            } else {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "unsupported node_ref '{trimmed}'; expected 'manual:<id>' or 'sub:<profile_id>:<id>'"
                    ),
                ));
            }
        }
    }

    if raw_targets.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "at least one target must be specified via 'node_ids' or 'node_refs'",
        ));
    }
    let timeout_secs = input
        .timeout_secs
        .unwrap_or(DEFAULT_NODE_PROBE_TIMEOUT_SECS)
        .clamp(MIN_NODE_PROBE_TIMEOUT_SECS, MAX_NODE_PROBE_TIMEOUT_SECS);

    let mut source_cache = BTreeMap::new();
    let mut dns_resolver = ProbeDnsResolver::new(profiles);
    let mut seen_keys: BTreeSet<(String, Vec<String>)> = BTreeSet::new();
    let mut prepared_targets = Vec::with_capacity(raw_targets.len());

    if let Some(explicit_dialers) = input.dialers.as_deref() {
        let explicit_profile_id = input
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ProfileId::parse)
            .transpose()?;
        let pool = profiles.pool_proxies()?;
        for raw_target in raw_targets {
            let (target_id, node_ref, target_profile_hint) = match raw_target {
                RawProbeTarget::ManualId(node_id) => {
                    let record = profiles.nodes().get(&node_id).ok_or_else(|| {
                        AppError::new(
                            ErrorCode::NotFound,
                            format!("manual node '{node_id}' not found"),
                        )
                    })?;
                    (
                        record.node_id.clone(),
                        format!("manual:{}", record.node_id),
                        None,
                    )
                }
                RawProbeTarget::Subscription {
                    profile_id,
                    selector,
                } => {
                    let cached = source_cache
                        .entry(profile_id.as_str().to_owned())
                        .or_insert_with(|| CachedSourceProxies::load(profiles, &profile_id))
                        .as_ref()
                        .map_err(Clone::clone)?;
                    let (target_node_id, _) = cached.resolve_selector(&profile_id, &selector)?;
                    let node_ref =
                        crate::config::subscription_node_ref(profile_id.as_str(), &target_node_id);
                    (target_node_id, node_ref, Some(profile_id))
                }
            };
            let mut prepared =
                prepare_route_from_pool(&pool, &target_id, node_ref, explicit_dialers)?;
            prepared.spec.dns = dns_resolver.resolve_route_dns(
                target_profile_hint.as_ref(),
                &target_id,
                explicit_dialers,
                explicit_profile_id.as_ref(),
            );
            let dedup_key = (prepared.node_id.clone(), prepared.dialers.clone());
            if seen_keys.insert(dedup_key) {
                prepared_targets.push(prepared);
            }
        }
    } else {
        let context_profile = match input
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw)
                if raw_targets
                    .iter()
                    .any(|target| matches!(target, RawProbeTarget::ManualId(_))) =>
            {
                let pid = ProfileId::parse(raw)?;
                let compiled = profiles.compiled_proxies_for_probe(&pid)?;
                Some(CompiledContext::build(
                    profiles,
                    pid,
                    compiled,
                    &mut source_cache,
                ))
            }
            _ => None,
        };

        for raw_target in raw_targets {
            let prepared = resolve_probe_target(
                profiles,
                raw_target,
                context_profile.as_ref(),
                &mut source_cache,
                &mut dns_resolver,
            )?;
            let dedup_key = (prepared.node_id.clone(), prepared.dialers.clone());
            if seen_keys.insert(dedup_key) {
                prepared_targets.push(prepared);
            }
        }
    }

    Ok(PreparedNodeProbeBatch {
        timeout_secs,
        targets: prepared_targets,
    })
}

fn commit_node_probe_metrics(
    backend: &mut Backend,
    auth: &AuthContext,
    timeout_secs: u64,
    provider: String,
    items: Vec<CompletedNodeProbeItem>,
) -> Result<McpNodeProbeIpOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;

    let mut results = Vec::with_capacity(items.len());
    let mut succeeded_count = 0usize;
    let mut observations = Vec::new();
    let mut result_indices = Vec::new();

    for item in items {
        let has_observation = item.probe.ipv4.is_some() || item.probe.ipv6.is_some();
        if has_observation {
            succeeded_count += 1;
        }
        let still_exists = if item.node_ref.starts_with("manual:") {
            backend.profiles.nodes().get(&item.node_id).is_some()
        } else {
            true
        };
        if has_observation && still_exists {
            result_indices.push(results.len());
            observations.push(crate::config::NodeMetricsEntry {
                node_id: item.node_id.clone(),
                dialers: item.dialers.clone(),
                revision: item.revision.clone(),
                ipv4: item.probe.ipv4.clone(),
                ipv6: item.probe.ipv6.clone(),
                delay_ms: None,
                probed_at: item.probed_at,
            });
        }

        results.push(McpNodeProbeResultItem {
            node_ref: item.node_ref,
            node_id: item.node_id,
            name: item.name,
            dialers: item.dialers,
            revision: item.revision,
            provider_id: item.probe.provider_id,
            ipv4: item.probe.ipv4.as_ref().map(to_mcp_ip_observation),
            ipv6: item.probe.ipv6.as_ref().map(to_mcp_ip_observation),
            ipv4_error: item.probe.ipv4_error,
            ipv6_error: item.probe.ipv6_error,
            probed_at: item.probed_at,
            metrics_saved: false,
        });
    }
    let saved = backend.profiles.record_node_metrics_batch(observations)?;
    for (index, applied) in result_indices.into_iter().zip(saved) {
        results[index].metrics_saved = applied;
    }

    let probed_count = results.len();
    let summary = format!(
        "Probed {probed_count} node(s) via isolated ephemeral core ({succeeded_count} succeeded, provider={provider})"
    );
    Ok(McpNodeProbeIpOutput {
        probed_count,
        succeeded_count,
        timeout_secs,
        provider,
        results,
        summary,
    })
}

pub(super) use crate::domain::MAX_NODE_DELAY_BATCH;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PreparedProviderDelayTarget {
    pub node_ref: String,
    pub provider: String,
    pub proxy: String,
}

#[derive(Clone, Debug)]
pub(super) struct PreparedNodeDelayBatch {
    pub url: String,
    pub timeout_ms: u32,
    pub ephemeral_targets: Vec<PreparedProbeTarget>,
    pub provider_targets: Vec<PreparedProviderDelayTarget>,
    pub immediate_errors: Vec<crate::domain::NodeDelayCompletedItem>,
    pub requested_count: usize,
}

/// Validate and partition a node-pool delay test batch into:
/// - `ephemeral_targets`: manual & static subscription nodes probed via isolated
///   [`crate::mihomo::probe::EphemeralProbeCore`] (works even with no active profile);
/// - `provider_targets`: live read-only provider nodes tested via Mihomo's native
///   `GET /providers/proxies/{provider}/{proxy}/healthcheck` endpoint;
/// - `immediate_errors`: per-target resolution failures that should not abort other targets.
pub(super) fn prepare_node_delay_batch(
    profiles: &crate::config::FileProfileStore,
    node_refs: &[String],
    url: &str,
    timeout_ms: u32,
    core_running: bool,
) -> Result<PreparedNodeDelayBatch, AppError> {
    let trimmed_url = url.trim();
    if !(trimmed_url.starts_with("http://") || trimmed_url.starts_with("https://"))
        || trimmed_url.chars().any(char::is_control)
        || url::Url::parse(trimmed_url).is_err()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "delay test URL must be a valid HTTP or HTTPS URL",
        ));
    }
    if !(1..=60_000).contains(&timeout_ms) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "delay test timeout must be between 1 and 60000 ms",
        ));
    }
    if node_refs.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "at least one node_ref is required for node delay test",
        ));
    }

    let mut seen_refs: BTreeSet<String> = BTreeSet::new();
    let mut parsed_targets: Vec<(String, crate::domain::NodeDelayTargetRef)> =
        Vec::with_capacity(node_refs.len());
    for raw in node_refs {
        let trimmed = raw.trim();
        let parsed = crate::domain::parse_node_delay_ref(raw)?;
        if seen_refs.insert(trimmed.to_owned()) {
            parsed_targets.push((trimmed.to_owned(), parsed));
        }
    }
    if parsed_targets.len() > MAX_NODE_DELAY_BATCH {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "batch size {} exceeds the maximum of {MAX_NODE_DELAY_BATCH} targets per node delay test",
                parsed_targets.len()
            ),
        ));
    }

    let mut source_cache = BTreeMap::new();
    let mut dns_resolver = ProbeDnsResolver::new(profiles);
    let mut ephemeral_targets = Vec::new();
    let mut provider_targets = Vec::new();
    let mut immediate_errors = Vec::new();

    for (raw_ref, parsed) in parsed_targets {
        let target = match parsed {
            crate::domain::NodeDelayTargetRef::Manual { node_id } => {
                RawProbeTarget::ManualId(node_id)
            }
            crate::domain::NodeDelayTargetRef::Subscription {
                profile_id,
                selector,
            } => RawProbeTarget::Subscription {
                profile_id,
                selector,
            },
            crate::domain::NodeDelayTargetRef::Provider {
                profile_id,
                provider,
                proxy,
            } => {
                if !core_running {
                    immediate_errors.push(crate::domain::NodeDelayCompletedItem {
                        node_ref: raw_ref,
                        delay_ms: None,
                        error: Some(AppError::new(
                            ErrorCode::CoreUnavailable,
                            "Mihomo runtime is not running",
                        )),
                    });
                    continue;
                }
                if profiles.selected() != Some(&profile_id) {
                    immediate_errors.push(crate::domain::NodeDelayCompletedItem {
                        node_ref: raw_ref,
                        delay_ms: None,
                        error: Some(AppError::new(
                            ErrorCode::Conflict,
                            format!(
                                "provider node belongs to inactive profile '{}'",
                                profile_id.as_str()
                            ),
                        )),
                    });
                    continue;
                }
                provider_targets.push(PreparedProviderDelayTarget {
                    node_ref: raw_ref,
                    provider,
                    proxy,
                });
                continue;
            }
        };
        match resolve_probe_target(profiles, target, None, &mut source_cache, &mut dns_resolver) {
            Ok(mut prepared) => {
                prepared.node_ref = raw_ref.clone();
                prepared.spec.id = raw_ref;
                ephemeral_targets.push(prepared);
            }
            Err(error) => immediate_errors.push(crate::domain::NodeDelayCompletedItem {
                node_ref: raw_ref,
                delay_ms: None,
                error: Some(error),
            }),
        }
    }

    let requested_count = ephemeral_targets.len() + provider_targets.len() + immediate_errors.len();
    Ok(PreparedNodeDelayBatch {
        url: trimmed_url.to_owned(),
        timeout_ms,
        ephemeral_targets,
        provider_targets,
        immediate_errors,
        requested_count,
    })
}

#[cfg(test)]
mod node_list_tests {
    use std::fs;

    use crate::{
        config::{DataPaths, UpsertManualNodeInput, lock},
        domain::{Profile, ProfileId, ProfileSource, UpdatePolicy},
    };

    #[test]
    fn handle_nodes_list_degrades_per_profile_when_one_profile_is_unindexed_or_corrupt() {
        let (mut backend, dir) = super::super::tests::test_backend("nodes-list-lenient");

        let manual = backend
            .profiles
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Manual-Exit".into()),
                    hidden: None,
                    tags: None,
                    proxy: serde_yaml::from_str(
                        "type: socks5\nserver: 198.51.100.9\nport: 1080\npassword: manual-secret\n",
                    )
                    .unwrap(),
                },
                None,
                100,
            )
            .unwrap();

        let healthy_id = ProfileId::parse("healthy_sub").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    healthy_id.clone(),
                    "Healthy Sub",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "proxies:\n  - name: HK-Good\n    type: socks5\n    server: 198.51.100.10\n    port: 1080\n    password: p1\n",
            )
            .unwrap();

        let broken_id = ProfileId::parse("broken_sub").unwrap();
        let broken_yaml = "proxies:\n  - name: Broken-Node\n    type: socks5\n    server: 198.51.100.20\n    port: 1080\n    password: p2\n";
        backend
            .profiles
            .import(
                Profile::new(
                    broken_id.clone(),
                    "Broken Sub",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                broken_yaml,
            )
            .unwrap();

        let paths = DataPaths::new(&dir);
        let broken_lock_path = paths.profile_lock_file(broken_id.as_str());

        // Case 1: unindexed legacy lock.json (missing `node_ids`) on one profile.
        let unindexed_lock = serde_json::json!({
            "version": 1,
            "source_sha256": lock::sha256_hex(broken_yaml.as_bytes()),
            "refreshed_at": 100,
        });
        fs::write(
            &broken_lock_path,
            serde_json::to_vec(&unindexed_lock).unwrap(),
        )
        .unwrap();

        let out = super::handle_nodes_list(&mut backend, "all", None, false).unwrap();
        assert_eq!(out.nodes.len(), 2);
        assert!(
            out.nodes
                .iter()
                .any(|node| node.node_id.as_deref() == Some(manual.node_id.as_str()))
        );
        assert!(out.nodes.iter().any(|node| node.name == "HK-Good"));
        assert!(!out.nodes.iter().any(|node| node.name == "Broken-Node"));
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("Broken Sub"));
        assert!(out.warnings[0].contains("Missing node ID"));

        // Case 2: corrupt lock.json on that profile still preserves healthy profiles + manual nodes.
        fs::write(&broken_lock_path, b"{not valid json").unwrap();
        let out_corrupt = super::handle_nodes_list(&mut backend, "all", None, false).unwrap();
        assert_eq!(out_corrupt.nodes.len(), 2);
        assert!(out_corrupt.nodes.iter().any(|node| node.name == "HK-Good"));
        assert_eq!(out_corrupt.warnings.len(), 1);
        assert!(out_corrupt.warnings[0].contains("Broken Sub"));

        backend.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_batch_delay_and_routes_inherit_profile_and_override_dns_configs() {
        let has_policy = |dns: &crate::mihomo::probe::ProbeDnsConfig, domain: &str| {
            dns.proxy_server_nameserver_policy
                .iter()
                .any(|(key, _)| key == domain)
        };
        let (mut backend, dir) = super::super::tests::test_backend("probe-dns-wiring");

        let sub_a_id = ProfileId::parse("sub_a").unwrap();
        let sub_a_yaml = r#"
mode: rule
hosts:
  "host-a.example.com": 198.51.100.10
dns:
  enable: true
  nameserver-policy:
    "+.sub-a.example.com":
      - https://doh-a.example.net:2096/dns-query/11111111-1111-1111-1111-111111111111#skip-cert-verify=true
    "geosite:cn,private": 223.5.5.5
proxies:
  - name: Node-A
    type: socks5
    server: n1.sub-a.example.com
    port: 1080
    password: pa
"#;
        backend
            .profiles
            .import(
                Profile::new(
                    sub_a_id.clone(),
                    "Sub A",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                sub_a_yaml,
            )
            .unwrap();

        let sub_b_id = ProfileId::parse("sub_b").unwrap();
        let sub_b_yaml = r#"
mode: rule
hosts:
  "host-b.example.com": 198.51.100.20
dns:
  enable: true
  nameserver-policy:
    "+.sub-b.example.com":
      - https://doh-b.example.net:2096/dns-query/22222222-2222-2222-2222-222222222222#skip-cert-verify=true
proxies:
  - name: Node-B
    type: socks5
    server: n1.sub-b.example.com
    port: 1080
    password: pb
"#;
        backend
            .profiles
            .import(
                Profile::new(
                    sub_b_id.clone(),
                    "Sub B",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                sub_b_yaml,
            )
            .unwrap();

        let manual = backend
            .profiles
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Manual-Exit".into()),
                    hidden: None,
                    tags: None,
                    proxy: serde_yaml::from_str(
                        "type: socks5\nserver: 198.51.100.50\nport: 1080\npassword: pm\n",
                    )
                    .unwrap(),
                },
                None,
                100,
            )
            .unwrap();

        let sub_a_node = backend
            .profiles
            .subscription_nodes(Some(&sub_a_id))
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let sub_b_node = backend
            .profiles
            .subscription_nodes(Some(&sub_b_id))
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let sub_a_ref = format!("sub:{}:{}", sub_a_id.as_str(), sub_a_node.node_id);
        let sub_b_ref = format!("sub:{}:{}", sub_b_id.as_str(), sub_b_node.node_id);
        let manual_ref = format!("manual:{}", manual.node_id);

        // 1. Subscription nodes inherit their own profile's DNS; manual node with no active
        //    profile and no dns_override falls back to baseline (`dns: None`).
        let batch = super::prepare_node_probe_batch(
            &backend.profiles,
            &crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: None,
                node_refs: Some(vec![
                    sub_a_ref.clone(),
                    sub_b_ref.clone(),
                    manual_ref.clone(),
                ]),
                dialers: None,
                profile_id: None,
                timeout_secs: Some(15),
            },
        )
        .unwrap();
        assert_eq!(batch.targets.len(), 3);
        let dns_a = batch.targets[0].spec.dns.as_ref().expect("sub_a DNS");
        assert!(has_policy(dns_a, "+.sub-a.example.com"));
        assert!(!has_policy(dns_a, "private"));
        assert!(dns_a.hosts.contains_key("host-a.example.com"));
        let dns_b = batch.targets[1].spec.dns.as_ref().expect("sub_b DNS");
        assert!(has_policy(dns_b, "+.sub-b.example.com"));
        assert_ne!(dns_a.fingerprint(), dns_b.fingerprint());
        assert!(batch.targets[2].spec.dns.is_none());

        // 2. Manual node with explicit `profile_id` inherits that profile's DNS.
        let manual_explicit = super::prepare_node_probe_batch(
            &backend.profiles,
            &crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(vec![manual.node_id.clone()]),
                node_refs: None,
                dialers: None,
                profile_id: Some(sub_a_id.as_str().to_owned()),
                timeout_secs: Some(15),
            },
        )
        .unwrap();
        assert!(has_policy(
            manual_explicit.targets[0]
                .spec
                .dns
                .as_ref()
                .expect("explicit profile DNS"),
            "+.sub-a.example.com",
        ));

        // 2b. Manual node with explicit `profile_id = sub_a` AND a subscription dialer
        //     from `sub_b` MUST preserve `sub_a` DNS/hosts while supplementing `sub_b` DNS/hosts.
        let manual_explicit_with_sub_dialer = super::prepare_node_probe_batch(
            &backend.profiles,
            &crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(vec![manual.node_id.clone()]),
                node_refs: None,
                dialers: Some(vec![sub_b_node.node_id.clone()]),
                profile_id: Some(sub_a_id.as_str().to_owned()),
                timeout_secs: Some(15),
            },
        )
        .unwrap();
        let combined_explicit_dns = manual_explicit_with_sub_dialer.targets[0]
            .spec
            .dns
            .as_ref()
            .expect("manual + explicit profile + sub dialer DNS");
        assert!(
            combined_explicit_dns
                .hosts
                .contains_key("host-a.example.com")
        );
        assert!(
            combined_explicit_dns
                .hosts
                .contains_key("host-b.example.com")
        );
        assert!(has_policy(combined_explicit_dns, "+.sub-a.example.com"));
        assert!(has_policy(combined_explicit_dns, "+.sub-b.example.com"));
        // Target's explicit profile `sub_a` policy comes AFTER dialer `sub_b` so `sub_a` wins.
        let explicit_order: Vec<&str> = combined_explicit_dns
            .proxy_server_nameserver_policy
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            explicit_order,
            vec!["+.sub-b.example.com", "+.sub-a.example.com"]
        );

        // 3. Node delay batch inherits subscription profile DNS as well.
        let delay_batch = super::prepare_node_delay_batch(
            &backend.profiles,
            &[sub_a_ref.clone(), manual_ref.clone()],
            "https://www.gstatic.com/generate_204",
            5000,
            false,
        )
        .unwrap();
        assert_eq!(delay_batch.ephemeral_targets.len(), 2);
        assert!(has_policy(
            delay_batch.ephemeral_targets[0]
                .spec
                .dns
                .as_ref()
                .expect("delay sub_a DNS"),
            "+.sub-a.example.com",
        ));

        // 4. Route DNS resolver inherits subscription relay's DNS when manual landing dials
        //    through a subscription relay, and merges when chaining across two profiles.
        let mut resolver = super::ProbeDnsResolver::new(&backend.profiles);
        let relay_route_dns = resolver
            .resolve_route_dns(
                None,
                &manual.node_id,
                std::slice::from_ref(&sub_a_node.node_id),
                None,
            )
            .expect("manual->sub_a route must inherit sub_a DNS");
        assert!(has_policy(&relay_route_dns, "+.sub-a.example.com"));
        let cross_route_dns = resolver
            .resolve_route_dns(
                None,
                &sub_a_node.node_id,
                std::slice::from_ref(&sub_b_node.node_id),
                None,
            )
            .expect("sub_a->sub_b route must merge both profiles' DNS");
        assert!(has_policy(&cross_route_dns, "+.sub-a.example.com"));
        assert!(has_policy(&cross_route_dns, "+.sub-b.example.com"));

        // 5. Selecting active profile `sub_a`: manual target inherits `sub_a` BOTH directly
        //    AND when dialing through a `sub_b` relay (matching `CompareNodeRoutes` rows!).
        backend.profiles.select(&sub_a_id).unwrap();
        let mut active_resolver = super::ProbeDnsResolver::new(&backend.profiles);
        let direct_row_dns = active_resolver
            .resolve_route_dns(None, &manual.node_id, &[], None)
            .expect("direct manual row inherits active sub_a DNS");
        assert!(direct_row_dns.hosts.contains_key("host-a.example.com"));
        assert!(has_policy(&direct_row_dns, "+.sub-a.example.com"));
        let relay_row_dns = active_resolver
            .resolve_route_dns(
                None,
                &manual.node_id,
                std::slice::from_ref(&sub_b_node.node_id),
                None,
            )
            .expect("relayed manual row must preserve active sub_a DNS and supplement sub_b DNS");
        assert!(relay_row_dns.hosts.contains_key("host-a.example.com"));
        assert!(relay_row_dns.hosts.contains_key("host-b.example.com"));
        assert!(has_policy(&relay_row_dns, "+.sub-a.example.com"));
        assert!(has_policy(&relay_row_dns, "+.sub-b.example.com"));

        // Selecting active profile `sub_b` switches manual default inheritance to `sub_b`.
        backend.profiles.select(&sub_b_id).unwrap();
        let manual_active = super::prepare_node_probe_batch(
            &backend.profiles,
            &crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(vec![manual.node_id.clone()]),
                node_refs: None,
                dialers: None,
                profile_id: None,
                timeout_secs: Some(15),
            },
        )
        .unwrap();
        assert!(has_policy(
            manual_active.targets[0]
                .spec
                .dns
                .as_ref()
                .expect("active profile DNS"),
            "+.sub-b.example.com",
        ));

        // 6. Enabling global `dns_override` overlays `settings_network.dns_yaml` while
        //    preserving profile static `hosts`.
        let mut net = backend.profiles.network_settings().unwrap();
        net.dns_override = true;
        net.dns_yaml = r#"
enable: true
nameserver-policy:
  "+.override.example.com":
    - https://doh-override.example.net/dns-query
"#
        .into();
        backend.profiles.set_network_override(Some(net)).unwrap();

        let overridden = super::prepare_node_probe_batch(
            &backend.profiles,
            &crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: None,
                node_refs: Some(vec![sub_a_ref]),
                dialers: None,
                profile_id: None,
                timeout_secs: Some(15),
            },
        )
        .unwrap();
        let overlaid_dns = overridden.targets[0]
            .spec
            .dns
            .as_ref()
            .expect("overridden DNS");
        assert!(has_policy(overlaid_dns, "+.override.example.com"));
        assert!(!has_policy(overlaid_dns, "+.sub-a.example.com"));
        assert!(overlaid_dns.hosts.contains_key("host-a.example.com"));

        backend.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
