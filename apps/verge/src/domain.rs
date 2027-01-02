mod desktop;
pub use desktop::{
    DesktopCapabilities, DesktopEnvironmentKind, GlobalHotkeyBackendKind, GlobalHotkeyState,
    GlobalHotkeyStatus,
};
mod system_proxy;
#[cfg(any(target_os = "windows", test))]
pub(crate) use system_proxy::translate_windows_bypass_entries;
pub use system_proxy::{DEFAULT_PROXY_BYPASS, SystemProxySettings, SystemProxyTarget};
mod tailscale;
pub use tailscale::{
    LoginUrl, TAILSCALE_PROXY, TailRemoteTarget, TailscaleOutboundMode, TailscaleSettings,
    TailscaleStatus, apply_tailscale_exit_nodes, is_tailscale_proxy_kind, tailscale_outbound_mode,
    validate_tailremote_targets,
};
pub(crate) use tailscale::{is_tailnet_ip, tailremote_display, tailremote_url};
mod network;
pub use network::{
    CoreNetworkSettings, ExternalControllerSettings, TunConfigSettings, TunFailureAlert,
    TunFailureReason, TunStack,
};
mod network_test;
pub use network_test::{
    BUILTIN_IP_PROVIDERS, CustomIpFieldMapping, CustomIpProviderConfig, CustomIpResponseFormat,
    IpEndpointInfo, IpProviderKind, IpProviderPresetInfo, IpProviderSettings,
    MAX_CUSTOM_TEST_SITES, MAX_IP_PROVIDER_NAME_BYTES, MAX_IP_PROVIDER_NAME_CHARS,
    MAX_IP_PROVIDER_PATH_CHARS, MAX_SITE_NAME_BYTES, MAX_SITE_NAME_CHARS, MAX_SITE_URL_BYTES,
    MAX_SITE_URL_CHARS, MultiSourceProbe, NETWORK_TEST_CACHE_TTL_MS, NetworkTestCacheFingerprint,
    NetworkTestCacheFreshness, NetworkTestCacheSnapshot, NetworkTestSite, OutboundIpPair,
    ResolvedRoute, RouteProbeResult, SITE_PROBE_HISTORY_LIMIT, SiteProbeResult, SiteRouteKind,
    active_proxy_node_label, builtin_network_test_sites, classify_route, country_flag_emoji,
    extract_json_dot_path, format_endpoint_location, ip_provider_preset_info,
    merged_network_test_sites, next_custom_site_id, normalize_ip_provider_settings,
    parse_custom_ip_response, parse_plaintext_ip, resolve_proxy_chain, site_host, site_initial,
    validate_custom_site_input, validate_custom_sites, validate_ip_provider_settings,
};
mod routing;
pub use routing::{
    BUILTIN_RULE_TARGETS, ConnectionPinCandidates, PinMatchKind, PinRuleRequest,
    is_builtin_rule_target, rule_identity_key, suggest_domain_suffix, validate_rule_target,
};

/// Non-blocking informational marker included in `PinConnectionRule` / `PreviewPinConnectionRule`
/// summaries when enabled JS scripts prepend rules ahead of the pinned rule after Profile Merge.
pub const SCRIPT_PRECEDENCE_NOTE: &str = "note: enabled script prepended other rules ahead of it";
mod automation;
pub use automation::{
    MAX_NETWORK_SCENES, NetworkContext, NetworkSceneAction, NetworkSceneMatch, NetworkSceneRule,
    NetworkSceneStatus, match_network_scene, validate_network_scenes,
};
mod rule_explain;
pub use rule_explain::{
    ExplainTargetKind, RuleExplanation, explain_rule, parse_explain_target, parse_pin_rule_spec,
};
mod dns_inspect;
pub use dns_inspect::{
    DnsPolicyEntry, DnsPolicyMatch, DnsSourceLayer, DnsSourcedEntry, DomainDnsExplanation,
    EffectiveDnsSnapshot, FakeIpFilterMatch, FakeIpFilterMode, FakeIpVerdict,
    explain_dns_for_domain,
};
mod mcp;
pub use crate::tap::{
    TapCaptureConfig, TapCommand, TapCommandOutput, TapRuleset, TapScopeMode, TapSessionStatus,
    TapUpstreamMode,
};
pub use mcp::{
    DEFAULT_MCP_PORT, MAX_AI_UNDO_SNAPSHOTS, MAX_MCP_PORT, MCP_AUDIT_LIMIT, MCP_SCOPE_READ,
    MCP_SCOPE_WRITE, MIN_MCP_PORT, McpAccessMode, McpAuditEntry, McpAuthKind, McpCallKind,
    McpClientGrant, McpRuntimeStatus, McpSettings, McpSnapshot, McpUndoSnapshotSummary,
    PendingMcpAuthRequest,
};

use std::{error::Error, fmt, time::Duration};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ProfileId(String);

impl ProfileId {
    pub fn parse(value: impl Into<String>) -> Result<Self, AppError> {
        let value = value.into();
        let valid = !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
        if !valid {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile id must contain only ASCII letters, numbers, '-' or '_'",
            ));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ProfileId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandRisk {
    ReadOnly,
    LowRiskWrite,
    PrivilegedWrite,
    Destructive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandActor {
    UserInterface,
    Tray,
    Agent,
    Scheduler,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommandApproval {
    pub max_risk: CommandRisk,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CommandContext {
    pub actor: CommandActor,
    pub approval: Option<CommandApproval>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoDataKind {
    GeoIp,
    GeoSite,
    Country,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppCommand {
    MoveProfile {
        id: ProfileId,
        up: bool,
    },
    UpdateGeoData {
        kind: GeoDataKind,
    },
    ImportGeoData {
        source: String,
    },
    CheckTailscale,
    GetCoreNetworkSettings,
    UpdateCoreNetworkSettings {
        settings: CoreNetworkSettings,
    },
    GetRuntimeSettings,
    GetApplicationSettings,
    GetHelperStatus,
    /// 安装/修复特权 helper（持久化系统变更，需 macOS 管理员授权）。
    InstallHelper,
    /// 卸载特权 helper（移除 LaunchDaemon 与二进制，不可自动恢复）。
    UninstallHelper,
    UpdateApplicationSettings {
        settings: ApplicationSettings,
    },
    UpdateSystemProxySettings {
        settings: Box<SystemProxySettings>,
    },
    UpdateNetworkScenes {
        scenes: Vec<NetworkSceneRule>,
    },
    UpdateTailRemoteTargets {
        targets: Vec<TailRemoteTarget>,
    },
    ExportApplicationSettings {
        destination: String,
    },
    PreviewApplicationSettingsImport {
        source: String,
    },
    ImportApplicationSettings {
        source: String,
    },
    ResetApplicationSettingsScope {
        scope: SettingsScope,
    },
    ExportDiagnostics {
        destination: String,
    },
    UpdateMihomo {
        version: String,
    },
    /// 检查应用或内核更新，只读，不写任何系统状态。
    CheckUpdate {
        target: UpdateTarget,
    },
    /// 下载、校验并替换当前 .app（高风险写入，UI 需确认；重启后生效）。
    UpdateApplication {
        version: String,
    },
    /// 退出守护进程并以新安装的 .app 重启（高风险写入，UI 需确认）。
    RestartApplication,
    /// 完整退出应用：守护进程先清理系统状态，再结束 GUI 与托盘。
    QuitApplication,
    ListProfiles,
    GetProfileYaml {
        id: ProfileId,
    },
    ImportProfile {
        id: ProfileId,
        name: String,
        yaml: String,
        source: ProfileSource,
        update_policy: UpdatePolicy,
    },
    ImportRemoteProfile {
        id: ProfileId,
        name: String,
        url: String,
        update_policy: UpdatePolicy,
        user_agent: Option<String>,
    },
    SelectProfile {
        id: ProfileId,
    },
    DeleteProfile {
        id: ProfileId,
    },
    UpdateProfileYaml {
        id: ProfileId,
        yaml: String,
    },
    UpdateProfileDetails {
        id: ProfileId,
        name: String,
        source: ProfileSource,
        update_policy: UpdatePolicy,
        user_agent: Option<String>,
    },
    GetProfileScript {
        id: Option<ProfileId>,
    },
    SaveScriptDraft {
        id: Option<ProfileId>,
        source: String,
    },
    PreviewProfileScript {
        id: Option<ProfileId>,
        profile: ProfileId,
        source: String,
    },
    SetProfileScript {
        id: Option<ProfileId>,
        source: Option<String>,
    },
    SetScriptEnabled {
        id: Option<ProfileId>,
        enabled: bool,
    },
    PublishScriptDraft {
        id: Option<ProfileId>,
        source: Option<String>,
        expected_revision: String,
    },
    GetMergeConfig,
    UpdateMergeConfig {
        yaml: String,
    },
    SetMergeEnabled {
        enabled: bool,
    },
    GetProfileMergeConfig {
        id: ProfileId,
    },
    PreviewProfileMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    UpdateProfileMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    SetProfileMergeEnabled {
        id: ProfileId,
        enabled: bool,
    },
    PinConnectionRule {
        request: PinRuleRequest,
    },
    UndoLastPinnedRule,
    PreviewPinConnectionRule {
        request: PinRuleRequest,
    },
    PreviewMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    PreviewMergeDiff {
        id: ProfileId,
        yaml: String,
    },
    GetMergedProfileYaml {
        id: ProfileId,
    },
    GetRuntimeConfigYaml,
    InspectEffectiveDns,
    RevealRuntimeConfig,
    AuditRuntimeConfig,
    GetRecentLogs {
        level: Option<String>,
        limit: usize,
    },
    UpdateRemoteProfile {
        id: ProfileId,
    },
    SetProfileUpdatePolicy {
        id: ProfileId,
        update_policy: UpdatePolicy,
    },
    GetMcpSnapshot,
    UpdateMcpSettings {
        settings: McpSettings,
    },
    RotateMcpStaticToken,
    RevokeMcpClient {
        client_id: String,
    },
    ClearMcpAuditLog,
    ResolveMcpAuthRequest {
        request_id: String,
        approved: bool,
        grant_write: bool,
    },
    GetNetworkTestCache,
    SaveNetworkTestCache {
        snapshot: Box<NetworkTestCacheSnapshot>,
    },
    DismissTunFailureAlert,
    DismissStartupConfigQuarantine,
    GetNodeYaml {
        node_ref: String,
        name: String,
    },
    ListNodes {
        #[serde(default)]
        source: String,
        #[serde(default)]
        include_hidden: bool,
        #[serde(default)]
        profile_id: Option<ProfileId>,
    },
    UpsertManualNode {
        #[serde(default)]
        node_id: Option<String>,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        tags: Option<Vec<String>>,
        #[serde(default)]
        uri: Option<String>,
        #[serde(default)]
        yaml: Option<String>,
        #[serde(default)]
        proxy: Option<Box<serde_json::Value>>,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    SetNodeHidden {
        #[serde(default)]
        node_id: Option<String>,
        #[serde(default)]
        node_ref: Option<String>,
        hidden: bool,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    DeleteManualNode {
        node_id: String,
        #[serde(default)]
        expected_revision: Option<u64>,
    },
    CompareNodeRoutes {
        node_id: String,
        relays: Vec<String>,
    },
    ProbeNodeIp {
        #[serde(default)]
        node_ids: Vec<String>,
        #[serde(default)]
        node_refs: Vec<String>,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    TestNodeDelay {
        #[serde(default)]
        node_refs: Vec<String>,
        url: String,
        timeout_ms: u32,
    },
    ApplyWithPendingRules {
        request: Box<AppCommand>,
    },
    ListRuleSets,
    SaveRuleSet {
        rule: Box<RuleSet>,
    },
    DeleteRuleSet {
        id: String,
    },
    GetComposition {
        id: ProfileId,
    },
    PreviewComposition {
        recipe: Box<ComposedRecipe>,
    },
    ComposeProfile {
        #[serde(default)]
        id: Option<ProfileId>,
        name: String,
        recipe: Box<ComposedRecipe>,
    },
    RegenerateComposedProfile {
        id: ProfileId,
    },
    GetPipelineConfig {
        #[serde(default)]
        id: Option<ProfileId>,
    },
    SavePipelineConfig {
        #[serde(default)]
        id: Option<ProfileId>,
        yaml: String,
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        expected_revision: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ComposedRecipe {
    pub version: u32,
    #[serde(rename = "verge-nodes")]
    pub nodes: Vec<ComposedNode>,
    #[serde(rename = "verge-groups")]
    pub groups: Vec<ComposedGroupSpec>,
    #[serde(rename = "verge-routing")]
    pub routing: ComposedRouting,
    /// Optional top-level Clash/Mihomo YAML overrides merged into the generated root mapping
    /// (for example `sniffer`, `hosts`, `tcp-concurrent`, `global-client-fingerprint`, or `mode`).
    /// Reserved keys managed by the composer (`proxies`, `proxy-groups`, `rules`, `rule-providers`)
    /// and YAML merge directives (`<<`) are always rejected. Over MCP, writes follow the
    /// `AGENT_ALLOWED_PIPELINE_KEYS` allowlist (`mode`, `log-level`, `tcp-concurrent`,
    /// `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle`,
    /// `proxy-providers`) and cannot alter or remove desktop-configured protected keys on overwrite.
    #[serde(
        rename = "verge-merge",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub verge_merge: Option<serde_json::Map<String, serde_json::Value>>,
}

impl Default for ComposedRecipe {
    fn default() -> Self {
        Self {
            version: 1,
            nodes: Vec::new(),
            groups: Vec::new(),
            routing: ComposedRouting::default(),
            verge_merge: None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ComposedNode {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialer: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ComposedGroupSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub group_type: String,
    pub proxies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ComposedRouting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_proxy: Option<String>,
    #[serde(default)]
    pub rules: Vec<ComposedRoute>,
    pub fallback: String,
}

impl Default for ComposedRouting {
    fn default() -> Self {
        Self {
            download_proxy: None,
            rules: Vec::new(),
            fallback: "Proxy".into(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ComposedRoute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruleset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_proxy: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub struct RuleSet {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub source: String,
    pub behavior: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payload: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<u64>,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComposedProfileResult {
    pub id: ProfileId,
    pub name: String,
    pub yaml: String,
    #[serde(default)]
    pub node_count: usize,
    pub missing_node_ids: Vec<String>,
    pub warnings: Vec<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProfileSource {
    Local,
    Remote { url: String },
    Composed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UpdatePolicy {
    Manual,
    Interval { seconds: u64 },
}

/// Last successful subscription response. Never store the raw header.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionUsage {
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub expires_at: Option<i64>,
}

impl SubscriptionUsage {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub source: ProfileSource,
    pub update_policy: UpdatePolicy,
    pub updated_at: i64,
    pub next_update_at: Option<i64>,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default, skip_serializing_if = "SubscriptionUsage::is_empty")]
    pub subscription: SubscriptionUsage,
    #[serde(default)]
    pub last_error: Option<String>,
    /// 订阅下载请求的自定义 User-Agent；None 使用默认 UA。
    #[serde(default)]
    pub user_agent: Option<String>,
}

impl Profile {
    pub fn new(
        id: ProfileId,
        name: impl Into<String>,
        source: ProfileSource,
        update_policy: UpdatePolicy,
        now: i64,
        user_agent: Option<String>,
    ) -> Result<Self, AppError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile name is empty",
            ));
        }
        if let ProfileSource::Remote { url } = &source
            && !(url.starts_with("https://") || url.starts_with("http://"))
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "remote profile URL must use HTTP or HTTPS",
            ));
        }
        let next_update_at = match &update_policy {
            UpdatePolicy::Manual => None,
            UpdatePolicy::Interval { seconds: 0 } => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "update interval must be greater than zero",
                ));
            }
            UpdatePolicy::Interval { seconds } => {
                let seconds = i64::try_from(*seconds).map_err(|_| {
                    AppError::new(ErrorCode::InvalidInput, "update interval is too large")
                })?;
                Some(now.checked_add(seconds).ok_or_else(|| {
                    AppError::new(ErrorCode::InvalidInput, "next update time overflowed")
                })?)
            }
        };
        Ok(Self {
            id,
            name,
            source,
            update_policy,
            updated_at: now,
            next_update_at,
            consecutive_failures: 0,
            subscription: SubscriptionUsage::default(),
            last_error: None,
            user_agent,
        })
    }

    pub fn kind_str(&self) -> &'static str {
        match &self.source {
            ProfileSource::Local => "local",
            ProfileSource::Remote { .. } => "remote",
            ProfileSource::Composed => "composed",
        }
    }

    pub fn is_composed(&self) -> bool {
        matches!(self.source, ProfileSource::Composed)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum AppCommandOutput {
    Tailscale(TailscaleStatus),
    CoreNetworkSettings(CoreNetworkSettings),
    RuntimeSettings(RuntimeSettings),
    ApplicationSettings(Box<ApplicationSettingsSnapshot>),
    HelperStatus(HelperStatus),
    ApplicationSettingsExported {
        path: String,
    },
    ApplicationSettingsImportPreview(SettingsImportPreview),
    DiagnosticsExported {
        path: String,
    },
    MihomoUpdated {
        version: String,
    },
    UpdateChecked(Option<AppUpdateStatus>),
    ApplicationUpdated {
        version: String,
        restart_required: bool,
    },
    Profiles {
        profiles: Vec<Profile>,
        selected: Option<ProfileId>,
    },
    ProfileYaml {
        id: ProfileId,
        yaml: String,
    },
    ProfileScript(crate::script::ProfileScript),
    ScriptPreview(crate::script::ScriptPreview),
    MergeConfigYaml {
        yaml: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    ProfileMergeConfigYaml {
        id: ProfileId,
        yaml: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    MergedProfileYaml {
        id: ProfileId,
        yaml: String,
    },
    RuntimeConfigYaml(RuntimeConfigSnapshot),
    EffectiveDns(Box<EffectiveDnsSnapshot>),
    PinnedRule {
        rule: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<ProfileId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    PinRulePreview {
        rule: String,
        next_merge_yaml: String,
        profile_id: Option<ProfileId>,
    },
    MergePreviewDiff(MergePreviewDiff),
    RuntimeConfigAudit(Option<RuntimeConfigAudit>),
    RecentLogs(Vec<LogEvent>),
    McpSnapshot(McpSnapshot),
    NetworkTestCache(Option<Box<NetworkTestCacheSnapshot>>),
    NodeYaml(String),
    NodesList(crate::mcp::backend::McpNodesListOutput),
    ManualNodeUpserted(Box<crate::mcp::backend::McpNodeUpsertOutput>),
    NodeHiddenUpdated(crate::mcp::backend::McpNodeSetHiddenOutput),
    ManualNodeDeleted {
        node_id: String,
        revision: u64,
        summary: String,
    },
    NodeProbeStarted {
        requested: usize,
        summary: String,
    },
    NodeDelayStarted {
        requested: usize,
        summary: String,
    },
    RuleSets {
        rules: Vec<RuleSet>,
        references: std::collections::BTreeMap<String, Vec<String>>,
        unreadable: Vec<String>,
    },
    Composition {
        id: ProfileId,
        name: String,
        recipe: Box<ComposedRecipe>,
    },
    CompositionPreview {
        yaml: String,
        warnings: Vec<String>,
    },
    CompositionReview {
        node_count: usize,
        warnings: Vec<String>,
    },
    ComposedProfile(Box<ComposedProfileResult>),
    PipelineConfig {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<ProfileId>,
        yaml: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        revision: String,
        #[serde(default)]
        steps: Vec<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
    },
    None,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MergeKeyChange {
    pub key: String,
    pub change_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MergePreviewDiff {
    pub profile_id: ProfileId,
    pub changed_keys: Vec<String>,
    pub changes: Vec<MergeKeyChange>,
    pub note: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeConfigSnapshot {
    pub yaml: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    pub core_running: bool,
    pub secret_redacted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeConfigAudit {
    pub severity: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// An opaque sRGB color, serialized as lowercase `#rrggbb`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AccentColor(u8, u8, u8);

impl AccentColor {
    pub const fn from_rgb_u32(rgb: u32) -> Self {
        Self((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self(r, g, b)
    }

    pub const fn rgb_u32(self) -> u32 {
        u32::from_be_bytes([0, self.0, self.1, self.2])
    }

    pub const fn to_rgb(self) -> (u8, u8, u8) {
        (self.0, self.1, self.2)
    }

    pub fn to_hex(self) -> String {
        format!("#{:06x}", self.rgb_u32())
    }

    pub fn to_hex_upper(self) -> String {
        format!("#{:06X}", self.rgb_u32())
    }

    /// Parses a normalized 6-digit hex color (`#RRGGBB` or `RRGGBB`, case-insensitive).
    pub fn parse(raw: &str) -> Result<Self, AppError> {
        let trimmed = raw.trim();
        let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "accent color must be a 6-digit hex color like #796295",
            ));
        }
        let value = u32::from_str_radix(digits, 16).map_err(|_| {
            AppError::new(
                ErrorCode::InvalidInput,
                "accent color must be a 6-digit hex color like #796295",
            )
        })?;
        Ok(Self::from_rgb_u32(value))
    }
}

impl fmt::Display for AccentColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:06x}", self.rgb_u32())
    }
}

impl Serialize for AccentColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for AccentColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(|error| serde::de::Error::custom(error.message))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ApplicationSettings {
    #[serde(default)]
    pub system_proxy: Box<SystemProxySettings>,
    #[serde(default)]
    pub theme: ThemePreference,
    /// 可选自定义主题主色；`None` 时保持品牌默认配色（浅色 `#796295`，深色 `#c9abe6`）。
    #[serde(default)]
    pub accent_color: Option<AccentColor>,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_log_limit")]
    pub log_limit: u16,
    #[serde(default)]
    pub auto_update_checks: AutomaticChecks,
    #[serde(default)]
    pub update_channel: crate::application::signed_update::Channel,
    /// Start Verge when the user logs in.
    #[serde(default)]
    pub launch_at_login: bool,
    /// Windows only. Start the daemon and tray without opening the GUI at login.
    #[serde(default)]
    pub launch_in_tray: bool,
    /// Local opt-in. Only an orderly shutdown with a live lease records intent.
    #[serde(default)]
    pub restore_tun_on_startup: bool,
    /// “显示/隐藏主窗口”的全局快捷键（如 `CmdOrCtrl+Shift+V`），`None` 表示禁用。
    #[serde(default)]
    pub global_hotkey: Option<String>,
    /// 网络场景自动触发规则（按 SSID / 活动网络服务名自动切换模式、节点或系统代理）。
    #[serde(default)]
    pub network_scenes: Vec<NetworkSceneRule>,
    /// 常用 TailRemote 远程桌面设备列表（仅用于快捷打开，不影响 Mihomo 运行配置）。
    #[serde(default)]
    pub tailremote_targets: Vec<TailRemoteTarget>,
    /// MitM 抓包范围与本地缓存配置（按需启动 verge-tapd 时生效）。
    #[serde(default)]
    pub tap: TapCaptureConfig,
    /// MitM 流量列表列显隐与主从分栏比例（经 Daemon 随 `settings.json` 持久化）。
    #[serde(default)]
    pub mitm_ui_prefs: MitmUiPrefs,
    /// 节点池列表的可选列显隐，随应用设置持久化。
    #[serde(default)]
    pub node_pool_columns: NodePoolColumnVisibility,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodePoolColumnVisibility {
    pub id: bool,
    pub name: bool,
    pub protocol: bool,
    pub source: bool,
    pub exit: bool,
    pub references: bool,
    pub delay: bool,
}

impl Default for NodePoolColumnVisibility {
    fn default() -> Self {
        Self {
            id: true,
            name: true,
            protocol: true,
            source: true,
            exit: true,
            references: false,
            delay: true,
        }
    }
}

pub const MITM_SPLIT_RATIO_DEFAULT: f32 = 0.44;
pub const MITM_SPLIT_RATIO_MIN: f32 = 0.28;
pub const MITM_SPLIT_RATIO_MAX: f32 = 0.72;

pub fn clamp_mitm_split_ratio(ratio: f32) -> f32 {
    if !ratio.is_finite() {
        return MITM_SPLIT_RATIO_DEFAULT;
    }
    ratio.clamp(MITM_SPLIT_RATIO_MIN, MITM_SPLIT_RATIO_MAX)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmFlowColumnVisibility {
    pub method: bool,
    pub status: bool,
    pub protocol: bool,
    pub content_type: bool,
    pub rules: bool,
    pub duration: bool,
    pub size: bool,
    pub started_at: bool,
}

impl Default for MitmFlowColumnVisibility {
    fn default() -> Self {
        Self {
            method: true,
            status: true,
            protocol: false,
            content_type: false,
            rules: false,
            duration: true,
            size: true,
            started_at: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MitmUiPrefs {
    pub columns: MitmFlowColumnVisibility,
    pub split_ratio: f32,
}

impl Default for MitmUiPrefs {
    fn default() -> Self {
        Self {
            columns: MitmFlowColumnVisibility::default(),
            split_ratio: MITM_SPLIT_RATIO_DEFAULT,
        }
    }
}

impl PartialEq for MitmUiPrefs {
    fn eq(&self, other: &Self) -> bool {
        self.columns == other.columns
            && clamp_mitm_split_ratio(self.split_ratio).to_bits()
                == clamp_mitm_split_ratio(other.split_ratio).to_bits()
    }
}

impl Eq for MitmUiPrefs {}

impl MitmUiPrefs {
    pub fn normalized(mut self) -> Self {
        self.split_ratio = clamp_mitm_split_ratio(self.split_ratio);
        self
    }

    pub fn validate(&self) -> Result<(), AppError> {
        if !self.split_ratio.is_finite()
            || !(MITM_SPLIT_RATIO_MIN..=MITM_SPLIT_RATIO_MAX).contains(&self.split_ratio)
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "mitm split_ratio must be finite and within valid bounds",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NetworkTestCommand {
    GetState,
    AddCustomSite { name: String, url: String },
    RemoveCustomSite { site_id: String },
    UpdateIpProvider { settings: Box<IpProviderSettings> },
}

impl NetworkTestCommand {
    pub fn risk(&self) -> CommandRisk {
        match self {
            Self::GetState => CommandRisk::ReadOnly,
            Self::AddCustomSite { .. }
            | Self::RemoveCustomSite { .. }
            | Self::UpdateIpProvider { .. } => CommandRisk::LowRiskWrite,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct NetworkTestConfigSnapshot {
    #[serde(default)]
    pub custom_sites: Vec<NetworkTestSite>,
    #[serde(default)]
    pub ip_provider: IpProviderSettings,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum NetworkTestCommandOutput {
    State(NetworkTestConfigSnapshot),
    CustomSiteAdded {
        added: NetworkTestSite,
        custom_sites: Vec<NetworkTestSite>,
    },
    CustomSiteRemoved {
        site_id: String,
        custom_sites: Vec<NetworkTestSite>,
    },
    IpProviderUpdated(IpProviderSettings),
}

impl Default for ApplicationSettings {
    fn default() -> Self {
        Self {
            system_proxy: Box::default(),
            theme: ThemePreference::System,
            accent_color: None,
            language: default_language(),
            log_limit: default_log_limit(),
            auto_update_checks: Default::default(),
            update_channel: Default::default(),
            launch_at_login: false,
            launch_in_tray: false,
            restore_tun_on_startup: false,
            global_hotkey: None,
            network_scenes: Vec::new(),
            tailremote_targets: Vec::new(),
            tap: TapCaptureConfig::default(),
            mitm_ui_prefs: MitmUiPrefs::default(),
            node_pool_columns: NodePoolColumnVisibility::default(),
        }
    }
}

impl ApplicationSettings {
    pub fn validate(&self) -> Result<(), AppError> {
        self.system_proxy.validate()?;
        if !crate::i18n::supports_language(&self.language) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "language must be a supported locale",
            ));
        }
        if !(100..=5_000).contains(&self.log_limit) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "log limit must be between 100 and 5000",
            ));
        }
        if let Some(hotkey) = &self.global_hotkey {
            GlobalHotkeySpec::parse(hotkey)?;
        }
        validate_network_scenes(&self.network_scenes)?;
        validate_tailremote_targets(&self.tailremote_targets)?;
        self.tap.validate()?;
        self.mitm_ui_prefs.validate()?;
        Ok(())
    }

    /// 只把指定作用域的字段恢复为默认值,其它字段保持不变;
    /// Profile 等不在应用设置内的数据不受影响。
    pub fn reset_scope(&mut self, scope: SettingsScope) {
        let defaults = Self::default();
        match scope {
            SettingsScope::Appearance => {
                self.theme = defaults.theme;
                self.accent_color = defaults.accent_color;
                self.language = defaults.language;
            }
            SettingsScope::Network => {
                self.system_proxy = defaults.system_proxy;
                self.restore_tun_on_startup = false;
            }
            SettingsScope::System => {
                self.log_limit = defaults.log_limit;
                self.auto_update_checks = AutomaticChecks::default();
                self.update_channel = Default::default();
                self.launch_at_login = defaults.launch_at_login;
                self.launch_in_tray = false;
                self.global_hotkey.clone_from(&defaults.global_hotkey);
                self.network_scenes = defaults.network_scenes;
            }
        }
    }
}

/// 全局快捷键的修饰键集合。`cmd_or_ctrl` 在 macOS 上是 Command，其它平台是 Ctrl。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HotkeyModifiers {
    pub cmd_or_ctrl: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// 全局快捷键可用的命名键（键名单大小写不敏感，归一化为这里的写法）。
/// 字母、数字和 F1–F12 不在此列，由解析器直接接受。
pub const GLOBAL_HOTKEY_NAMED_KEYS: &[&str] = &[
    "Space",
    "Tab",
    "Enter",
    "Escape",
    "Backspace",
    "Delete",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Up",
    "Down",
    "Left",
    "Right",
    "Minus",
    "Equal",
    "Comma",
    "Period",
    "Slash",
    "Backslash",
    "Semicolon",
    "Quote",
    "Backquote",
    "BracketLeft",
    "BracketRight",
];

/// 解析校验过的全局快捷键：至少一个修饰键 + 规范化键名（如 `V`、`F5`、`Space`）。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GlobalHotkeySpec {
    pub modifiers: HotkeyModifiers,
    pub key: String,
}

impl GlobalHotkeySpec {
    /// 解析 `CmdOrCtrl+Shift+V` 风格的快捷键字符串。大小写与常见别名
    /// （cmd/command/meta/super、ctrl/control、alt/option、return/esc 等）都会归一化；
    /// 没有修饰键、键名不在支持范围内或含控制字符都会被拒绝。
    pub fn parse(value: &str) -> Result<Self, AppError> {
        let invalid = |message: &str| AppError::new(ErrorCode::InvalidInput, message.to_owned());
        if value.trim() != value || value.chars().any(char::is_control) {
            return Err(invalid(
                "global hotkey must not have leading/trailing whitespace or control characters",
            ));
        }
        let tokens = value.split('+').map(str::trim).collect::<Vec<_>>();
        if tokens.iter().any(|token| token.is_empty()) {
            return Err(invalid("global hotkey contains an empty token"));
        }
        let Some((key_token, modifier_tokens)) = tokens.split_last() else {
            return Err(invalid("global hotkey is empty"));
        };
        let mut modifiers = HotkeyModifiers::default();
        for token in modifier_tokens {
            let slot = match token.to_ascii_lowercase().as_str() {
                "cmdorctrl" | "command" | "cmd" | "meta" | "super" => &mut modifiers.cmd_or_ctrl,
                "ctrl" | "control" => &mut modifiers.ctrl,
                "alt" | "option" => &mut modifiers.alt,
                "shift" => &mut modifiers.shift,
                _ => {
                    return Err(invalid(&format!(
                        "unsupported global hotkey modifier '{token}'"
                    )));
                }
            };
            if *slot {
                return Err(invalid(&format!(
                    "duplicate global hotkey modifier '{token}'"
                )));
            }
            *slot = true;
        }
        if modifiers == HotkeyModifiers::default() {
            return Err(invalid("global hotkey requires at least one modifier"));
        }
        let key = normalize_hotkey_key(key_token)
            .ok_or_else(|| invalid(&format!("unsupported global hotkey key '{key_token}'")))?;
        Ok(Self { modifiers, key })
    }

    /// 规范化字符串（修饰键固定顺序），用于比较和注册。
    pub fn normalized(&self) -> String {
        let mut parts = Vec::new();
        if self.modifiers.cmd_or_ctrl {
            parts.push("CmdOrCtrl");
        }
        if self.modifiers.ctrl {
            parts.push("Ctrl");
        }
        if self.modifiers.alt {
            parts.push("Alt");
        }
        if self.modifiers.shift {
            parts.push("Shift");
        }
        parts.push(&self.key);
        parts.join("+")
    }
}

fn normalize_hotkey_key(token: &str) -> Option<String> {
    if token.len() == 1 {
        let character = token.chars().next()?;
        return character
            .is_ascii_alphanumeric()
            .then(|| character.to_ascii_uppercase().to_string());
    }
    if let Some(number) = token
        .strip_prefix(['F', 'f'])
        .and_then(|rest| rest.parse::<u8>().ok())
        && (1..=12).contains(&number)
    {
        return Some(format!("F{number}"));
    }
    GLOBAL_HOTKEY_NAMED_KEYS
        .iter()
        .find(|name| name.eq_ignore_ascii_case(token))
        .or_else(|| match token.to_ascii_lowercase().as_str() {
            "return" => Some(&"Enter"),
            "esc" => Some(&"Escape"),
            "del" => Some(&"Delete"),
            _ => None,
        })
        .map(|name| (*name).to_owned())
}

/// 恢复默认值的作用域划分。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsScope {
    /// 外观:主题、主题色、语言。
    Appearance,
    /// 网络:预留给持久化的网络偏好。
    Network,
    /// 系统:日志缓冲、登录启动、全局快捷键。
    System,
}

/// 设置导入预览中的单字段差异。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SettingsFieldChange {
    pub field: String,
    pub old: String,
    pub new: String,
}

/// 设置导入前的差异预览:校验通过的待导入设置 + 逐字段 old→new 列表。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SettingsImportPreview {
    pub settings: ApplicationSettings,
    pub changes: Vec<SettingsFieldChange>,
}

fn default_language() -> String {
    "en".into()
}

const fn default_log_limit() -> u16 {
    500
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ApplicationSettingsSnapshot {
    pub settings: ApplicationSettings,
    pub data_directory: String,
    /// 运行实例的构建版本。
    #[serde(default)]
    pub app_version: Option<String>,
    /// 最近一次网络上下文探测与场景命中状态。
    #[serde(default)]
    pub network_scene_status: NetworkSceneStatus,
}

/// Startup notice emitted when one or more persisted files failed version/schema/parse
/// validation and were quarantined into `<data_dir>/backups/incompatible-<timestamp>/`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StartupConfigQuarantineNotice {
    pub backup_dir: String,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateTarget {
    App,
    Mihomo,
    Tap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomaticChecks {
    pub app: bool,
    pub mihomo: bool,
    pub tap: bool,
}

impl Default for AutomaticChecks {
    fn default() -> Self {
        Self {
            app: true,
            mihomo: false,
            tap: false,
        }
    }
}

impl AutomaticChecks {
    pub fn enabled(self, target: UpdateTarget) -> bool {
        match target {
            UpdateTarget::App => self.app,
            UpdateTarget::Mihomo => self.mihomo,
            UpdateTarget::Tap => self.tap,
        }
    }

    pub fn set(&mut self, target: UpdateTarget, enabled: bool) {
        match target {
            UpdateTarget::App => self.app = enabled,
            UpdateTarget::Mihomo => self.mihomo = enabled,
            UpdateTarget::Tap => self.tap = enabled,
        }
    }
}

/// 应用或内核的只读更新快照。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppUpdateStatus {
    /// 当前版本，未安装 Verge Tap 或未打包的应用可能没有版本号。
    pub current_version: Option<String>,
    /// 当前平台可用的发布版本。
    pub latest_version: String,
    /// 是否有可安装的新版本。
    pub update_available: bool,
    /// 对应平台的发布资产地址。
    pub asset_url: String,
    #[serde(default)]
    pub release_notes: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperIncompatibilityReason {
    ProtocolMismatch,
    MissingCapability,
    ManagedCoreMismatch,
    DataDirMismatch,
    Unreachable,
}

impl HelperIncompatibilityReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::MissingCapability => "missing_capability",
            Self::ManagedCoreMismatch => "managed_core_mismatch",
            Self::DataDirMismatch => "data_dir_mismatch",
            Self::Unreachable => "unreachable",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::ProtocolMismatch => "settings.helper.reason.protocol_mismatch",
            Self::MissingCapability => "settings.helper.reason.missing_capability",
            Self::ManagedCoreMismatch => "settings.helper.reason.managed_core_mismatch",
            Self::DataDirMismatch => "settings.helper.reason.data_dir_mismatch",
            Self::Unreachable => "settings.helper.reason.unreachable",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HelperStatus {
    NotInstalled,
    Ready {
        protocol_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper_version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bundled_version: Option<String>,
        #[serde(default)]
        upgrade_available: bool,
    },
    Incompatible {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<HelperIncompatibilityReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        protocol_version: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        helper_version: Option<String>,
    },
}

impl HelperStatus {
    pub fn ready(protocol_version: u32) -> Self {
        Self::Ready {
            protocol_version,
            helper_version: None,
            bundled_version: None,
            upgrade_available: false,
        }
    }

    pub fn incompatible(
        reason: Option<HelperIncompatibilityReason>,
        message: impl Into<String>,
    ) -> Self {
        Self::Incompatible {
            message: message.into(),
            reason,
            protocol_version: None,
            helper_version: None,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub fn upgrade_available(&self) -> bool {
        matches!(
            self,
            Self::Ready {
                upgrade_available: true,
                ..
            }
        )
    }

    pub fn needs_install_or_repair(&self) -> bool {
        matches!(self, Self::NotInstalled | Self::Incompatible { .. })
    }
}

const fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeSettings {
    pub system_proxy_services: Vec<String>,
    pub system_proxy_endpoint: ProxyEndpoint,
    pub system_proxy_socks_endpoint: Option<ProxyEndpoint>,
    /// 当前生效配置是否提供 macOS 统一系统代理所需的非零 `mixed-port`。
    #[serde(default = "default_true")]
    pub system_proxy_unified: bool,
}

impl RuntimeSettings {
    /// 仅在存在非零 `mixed-port` 时允许开启统一系统代理。
    pub fn supports_system_proxy(&self) -> bool {
        self.system_proxy_unified && self.system_proxy_endpoint.port > 0
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppCommandResult {
    pub output: AppCommandOutput,
    pub summary: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Rule,
    Global,
    Direct,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyGroup {
    pub name: String,
    pub kind: String,
    pub selected: Option<String>,
    pub members: Vec<String>,
}

/// One controller snapshot; node details are shared by all group occurrences.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxySnapshot {
    pub groups: Vec<ProxyGroup>,
    pub proxies: std::collections::BTreeMap<String, ProxyDetails>,
}

impl ProxySnapshot {
    pub fn delay_provider(&self, proxy: &str) -> Result<Option<&str>, AppError> {
        self.proxies
            .get(proxy)
            .map(|details| details.provider.as_deref())
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ProxyDelayFailed,
                    format!("Proxy '{proxy}' is missing or its provider is ambiguous"),
                )
            })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyDetails {
    /// Set only for group members uniquely resolved outside Mihomo's /proxies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub kind: String,
    pub udp: Option<bool>,
    #[serde(default)]
    pub xudp: bool,
    #[serde(default)]
    pub tfo: bool,
    #[serde(default)]
    pub mptcp: bool,
    #[serde(default)]
    pub smux: bool,
    #[serde(default)]
    pub hidden: bool,
    pub selected: Option<String>,
    pub delay: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_exit_node: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RuleEntry {
    pub kind: String,
    pub payload: String,
    pub proxy: String,
    pub size: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Proxy,
    Rule,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProviderSummary {
    pub name: String,
    pub kind: ProviderKind,
    pub vehicle: String,
    pub updated_at: String,
    pub item_count: usize,
}

/// Strictly read-only live proxy node returned by Mihomo `GET /providers/proxies`.
/// Never fabricates credentials, server/port, or `content_fp`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LiveProviderNode {
    pub provider: String,
    pub vehicle: String,
    pub name: String,
    pub protocol: String,
    pub udp: Option<bool>,
    pub delay: Option<u32>,
}

impl ProviderSummary {
    pub fn is_updatable(&self) -> bool {
        self.vehicle.eq_ignore_ascii_case("HTTP") || self.vehicle.eq_ignore_ascii_case("File")
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct NetworkSettings {
    pub tun_enabled: bool,
    pub dns_enabled: bool,
    pub ipv6_enabled: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RealtimeTopic {
    Traffic,
    Memory,
    Connections,
    Logs,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TrafficEvent {
    pub up: u64,
    pub down: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryEvent {
    pub inuse: u64,
    #[serde(default)]
    pub oslimit: u64,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum LogSource {
    #[default]
    Mihomo,
    App,
    Tap,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LogEvent {
    #[serde(default)]
    pub source: LogSource,
    #[serde(rename = "type")]
    pub level: String,
    pub payload: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ConnectionSnapshot {
    pub upload_total: u64,
    pub download_total: u64,
    pub connection_count: usize,
    #[serde(default)]
    pub connections: Vec<Connection>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Connection {
    pub id: String,
    pub network: String,
    pub source: String,
    pub destination: String,
    pub host: String,
    pub process: String,
    pub upload: u64,
    pub download: u64,
    pub start: String,
    pub rule: String,
    pub rule_payload: String,
    pub chains: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ClosedConnectionEntry {
    #[serde(flatten)]
    pub connection: Connection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum RealtimeEvent {
    Traffic(TrafficEvent),
    Memory(MemoryEvent),
    Connections(ConnectionSnapshot),
    Log(LogEvent),
    Reconnecting {
        attempt: u32,
        delay: Duration,
    },
    McpActivity(McpAuditEntry),
    McpAuthPending(PendingMcpAuthRequest),
    McpClientsUpdated(Vec<McpClientGrant>),
    TunFailureAlert(Option<TunFailureAlert>),
    GlobalHotkeyStatus(GlobalHotkeyStatus),
    NodeRoutesCompared(Result<Vec<crate::config::NodeMetricsEntry>, AppError>),
    NodeProbeCompleted {
        revision: u64,
        items: Vec<NodeProbeCompletedItem>,
    },
    NodeDelayCompleted {
        items: Vec<NodeDelayCompletedItem>,
    },
    NetworkChanged,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeDelayCompletedItem {
    pub node_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<AppError>,
}

/// Maximum number of distinct node references in one delay test request.
pub(crate) const MAX_NODE_DELAY_BATCH: usize = 24;

/// Parsed target reference for independent node-pool delay testing.
///
/// Static subscriptions temporarily use `sub:<profile_id>:<name>` for precise
/// addressing (disambiguating nodes that share a `content_fp` within the same
/// profile); keep formatting and parsing encapsulated here for future changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NodeDelayTargetRef {
    Manual {
        node_id: String,
    },
    Subscription {
        profile_id: ProfileId,
        selector: String,
    },
    Provider {
        profile_id: ProfileId,
        provider: String,
        proxy: String,
    },
}

/// Build the delay-testing addressing key for a static subscription node.
/// Encapsulated so future addressing changes only require updating one helper.
pub fn format_subscription_delay_ref(profile_id: &str, name: &str) -> String {
    format!("sub:{}:{}", profile_id.trim(), name.trim())
}

pub(crate) fn provider_node_ref(profile: &ProfileId, provider: &str, name: &str) -> String {
    let provider = provider.replace('%', "%25").replace(':', "%3A");
    format!("provider:{}:{provider}:{name}", profile.as_str())
}

/// Parse a canonical node-pool delay target reference:
/// - `manual:<id>`
/// - `sub:<profile_id>:<id>`
/// - `provider:<profile_id>:<provider>:<name>`
pub fn parse_node_delay_ref(raw: &str) -> Result<NodeDelayTargetRef, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || raw.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "node_ref must not be empty or contain control characters",
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("manual:") {
        let node_id = rest.trim();
        if node_id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "manual node_ref must include a non-empty node_id",
            ));
        }
        return Ok(NodeDelayTargetRef::Manual {
            node_id: node_id.to_owned(),
        });
    }
    if let Some(rest) = trimmed.strip_prefix("sub:") {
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
        return Ok(NodeDelayTargetRef::Subscription {
            profile_id,
            selector: selector.to_owned(),
        });
    }
    if let Some(rest) = trimmed.strip_prefix("provider:") {
        let Some((pid_raw, after_pid)) = rest.split_once(':') else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "invalid provider node_ref '{trimmed}'; expected 'provider:<profile_id>:<provider>:<name>'"
                ),
            ));
        };
        let Some((provider, proxy)) = after_pid.split_once(':') else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "invalid provider node_ref '{trimmed}'; expected 'provider:<profile_id>:<provider>:<name>'"
                ),
            ));
        };
        let provider = provider.trim();
        let proxy = proxy.trim();
        if pid_raw.trim().is_empty() || provider.is_empty() || proxy.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "invalid provider node_ref '{trimmed}'; expected 'provider:<profile_id>:<provider>:<name>'"
                ),
            ));
        }
        let profile_id = ProfileId::parse(pid_raw.trim())?;
        return Ok(NodeDelayTargetRef::Provider {
            profile_id,
            provider: provider.replace("%3A", ":").replace("%25", "%"),
            proxy: proxy.to_owned(),
        });
    }
    Err(AppError::new(
        ErrorCode::InvalidInput,
        format!(
            "unsupported node_ref '{trimmed}'; expected 'manual:<id>', 'sub:<profile_id>:<id>', or 'provider:<profile_id>:<provider>:<name>'"
        ),
    ))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeProbeCompletedItem {
    pub node_ref: String,
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialers: Vec<String>,
    pub ipv4: Option<crate::config::IpFamilyObservation>,
    pub ipv6: Option<crate::config::IpFamilyObservation>,
    pub ipv4_error: Option<String>,
    pub ipv6_error: Option<String>,
    pub probed_at: i64,
    pub provider_id: String,
    pub revision: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeCommand {
    GetVersion,
    GetMode,
    SetMode {
        mode: RunMode,
    },
    ListProxyGroups,
    ListRules,
    ListProviders,
    ListConnections,
    GetNetworkSettings,
    SetNetworkSettings {
        settings: NetworkSettings,
    },
    UpdateProvider {
        kind: ProviderKind,
        name: String,
    },
    SelectProxy {
        group: String,
        proxy: String,
    },
    TestProxyDelay {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        proxy: String,
        url: String,
        timeout_ms: u32,
    },
    CloseConnection {
        id: String,
    },
    CloseAllConnections,
    StartRealtime {
        topics: Vec<RealtimeTopic>,
    },
    StopRealtime,
    DrainRealtime,
}

impl RuntimeCommand {
    pub fn risk(&self) -> CommandRisk {
        match self {
            Self::GetVersion
            | Self::GetMode
            | Self::ListProxyGroups
            | Self::ListRules
            | Self::ListProviders
            | Self::ListConnections
            | Self::GetNetworkSettings
            | Self::StartRealtime { .. }
            | Self::StopRealtime
            | Self::DrainRealtime => CommandRisk::ReadOnly,
            Self::SelectProxy { .. }
            | Self::TestProxyDelay { .. }
            | Self::CloseAllConnections
            | Self::CloseConnection { .. }
            | Self::UpdateProvider { .. } => CommandRisk::LowRiskWrite,
            Self::SetMode { .. } | Self::SetNetworkSettings { .. } => CommandRisk::PrivilegedWrite,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum RuntimeCommandOutput {
    None,
    Version(String),
    Mode(RunMode),
    ProxyGroups(ProxySnapshot),
    Rules(Vec<RuleEntry>),
    Providers(Vec<ProviderSummary>),
    Connections(ConnectionSnapshot),
    NetworkSettings(NetworkSettings),
    Delay(u32),
    Realtime(Vec<RealtimeEvent>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RuntimeCommandResult {
    pub output: RuntimeCommandOutput,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyEndpoint {
    pub host: String,
    pub port: u16,
}

impl ProxyEndpoint {
    pub fn new(host: impl Into<String>, port: u16) -> Result<Self, AppError> {
        let host = host.into();
        if host.trim().is_empty() || host.chars().any(char::is_control) || port == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "proxy endpoint must have a valid host and non-zero port",
            ));
        }
        Ok(Self { host, port })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProxyProtocolState {
    pub enabled: bool,
    pub endpoint: ProxyEndpoint,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AutoProxyState {
    pub enabled: bool,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SystemProxyServiceState {
    pub service: String,
    pub web: ProxyProtocolState,
    pub secure_web: ProxyProtocolState,
    pub socks: ProxyProtocolState,
    pub auto_proxy: AutoProxyState,
    pub bypass: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SystemProxyState {
    pub services: Vec<SystemProxyServiceState>,
    pub recovery_pending: bool,
}

impl SystemProxyState {
    /// Shared by GUI and tray: all services must use one complete proxy mode.
    pub fn unified_enabled(&self) -> bool {
        let Some(first) = self.services.first() else {
            return false;
        };
        self.services.iter().all(|service| {
            if first.auto_proxy.enabled {
                service.auto_proxy.enabled
                    && first
                        .auto_proxy
                        .url
                        .as_ref()
                        .is_some_and(|url| !url.is_empty())
                    && service.auto_proxy.url == first.auto_proxy.url
                    && !service.web.enabled
                    && !service.secure_web.enabled
                    && !service.socks.enabled
            } else {
                !service.auto_proxy.enabled
                    && [&service.web, &service.secure_web, &service.socks]
                        .iter()
                        .all(|proxy| proxy.enabled && proxy.endpoint == first.web.endpoint)
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SystemProxyCommand {
    GetState,
    /// Use the daemon-owned host, mixed port, PAC mode and bypass settings.
    SetEnabled {
        enabled: bool,
    },
    RecoverPending,
}

impl SystemProxyCommand {
    pub fn risk(&self) -> CommandRisk {
        match self {
            Self::GetState => CommandRisk::ReadOnly,
            Self::SetEnabled { .. } | Self::RecoverPending => CommandRisk::PrivilegedWrite,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SystemProxyCommandResult {
    pub state: SystemProxyState,
    pub summary: String,
}

impl AppCommand {
    pub fn risk(&self) -> CommandRisk {
        match self {
            Self::CheckTailscale
            | Self::GetCoreNetworkSettings
            | Self::GetRuntimeSettings
            | Self::GetApplicationSettings
            | Self::GetHelperStatus
            | Self::PreviewApplicationSettingsImport { .. }
            | Self::ListProfiles
            | Self::GetProfileYaml { .. }
            | Self::GetProfileScript { .. }
            | Self::PreviewProfileScript { .. }
            | Self::GetMergeConfig
            | Self::GetProfileMergeConfig { .. }
            | Self::PreviewMergeConfig { .. }
            | Self::PreviewProfileMergeConfig { .. }
            | Self::PreviewMergeDiff { .. }
            | Self::PreviewPinConnectionRule { .. }
            | Self::GetMergedProfileYaml { .. }
            | Self::GetRuntimeConfigYaml
            | Self::InspectEffectiveDns
            | Self::RevealRuntimeConfig
            | Self::AuditRuntimeConfig
            | Self::GetRecentLogs { .. }
            | Self::CheckUpdate { .. }
            | Self::GetMcpSnapshot
            | Self::GetNetworkTestCache
            | Self::GetNodeYaml { .. }
            | Self::ListRuleSets
            | Self::GetComposition { .. }
            | Self::PreviewComposition { .. }
            | Self::ListNodes { .. }
            | Self::GetPipelineConfig { .. } => CommandRisk::ReadOnly,
            Self::MoveProfile { .. }
            | Self::ImportProfile { .. }
            | Self::ImportRemoteProfile { .. }
            | Self::SelectProfile { .. }
            | Self::UpdateProfileDetails { .. }
            | Self::SaveScriptDraft { .. }
            | Self::SetProfileScript { .. }
            | Self::SetScriptEnabled { .. }
            | Self::PublishScriptDraft { .. }
            | Self::UpdateProfileYaml { .. }
            | Self::UpdateMergeConfig { .. }
            | Self::SetMergeEnabled { .. }
            | Self::UpdateProfileMergeConfig { .. }
            | Self::SetProfileMergeEnabled { .. }
            | Self::PinConnectionRule { .. }
            | Self::UndoLastPinnedRule
            | Self::UpdateRemoteProfile { .. }
            | Self::SetProfileUpdatePolicy { .. }
            | Self::UpdateApplicationSettings { .. }
            | Self::UpdateTailRemoteTargets { .. }
            | Self::ExportApplicationSettings { .. }
            | Self::ImportApplicationSettings { .. }
            | Self::ResetApplicationSettingsScope { .. }
            | Self::ExportDiagnostics { .. }
            | Self::UpdateMcpSettings { .. }
            | Self::RotateMcpStaticToken
            | Self::RevokeMcpClient { .. }
            | Self::ClearMcpAuditLog
            | Self::ResolveMcpAuthRequest { .. }
            | Self::SaveNetworkTestCache { .. }
            | Self::DismissTunFailureAlert
            | Self::DismissStartupConfigQuarantine
            | Self::UpsertManualNode { .. }
            | Self::SetNodeHidden { .. }
            | Self::DeleteManualNode { .. }
            | Self::CompareNodeRoutes { .. }
            | Self::ProbeNodeIp { .. }
            | Self::TestNodeDelay { .. }
            | Self::ApplyWithPendingRules { .. }
            | Self::SaveRuleSet { .. }
            | Self::DeleteRuleSet { .. }
            | Self::ComposeProfile { .. }
            | Self::RegenerateComposedProfile { .. }
            | Self::SavePipelineConfig { .. } => CommandRisk::LowRiskWrite,
            Self::UpdateNetworkScenes { scenes } => {
                if scenes.iter().any(|rule| rule.action.system_proxy.is_some()) {
                    CommandRisk::PrivilegedWrite
                } else {
                    CommandRisk::LowRiskWrite
                }
            }
            Self::UpdateCoreNetworkSettings { .. }
            | Self::UpdateSystemProxySettings { .. }
            | Self::UpdateGeoData { .. }
            | Self::ImportGeoData { .. }
            | Self::UpdateMihomo { .. }
            | Self::InstallHelper
            | Self::UpdateApplication { .. }
            | Self::RestartApplication => CommandRisk::PrivilegedWrite,
            Self::QuitApplication | Self::UninstallHelper | Self::DeleteProfile { .. } => {
                CommandRisk::Destructive
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidInput,
    NotFound,
    Conflict,
    PermissionDenied,
    ValidationFailed,
    StorageFailed,
    PlatformFailed,
    CoreUnavailable,
    RequestTimeout,
    ProxyDelayFailed,
    CoreRejectedConfig,
    ConfigValidationAborted,
    ConfigValidationTimeout,
    RuleSetsUnavailable,
    /// A newer peer may introduce codes without breaking the enclosing error response.
    /// Keep its message, but do not infer core health or recovery actions from an unknown code.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

impl Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_id_rejects_path_components() {
        assert_eq!(
            ProfileId::parse("../profile").unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn commands_expose_risk_before_dispatch() {
        let command = AppCommand::DeleteProfile {
            id: ProfileId::parse("daily").unwrap(),
        };
        assert_eq!(command.risk(), CommandRisk::Destructive);
        // helper 安装是高权限写入（管理员授权），卸载是破坏性系统变更。
        assert_eq!(
            AppCommand::InstallHelper.risk(),
            CommandRisk::PrivilegedWrite
        );
        assert_eq!(AppCommand::UninstallHelper.risk(), CommandRisk::Destructive);
        // 应用自身更新：检查只读，替换与重启是高权限写入（UI 确认 + CommandBus 授权）。
        assert_eq!(
            AppCommand::CheckUpdate {
                target: UpdateTarget::App
            }
            .risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            AppCommand::UpdateApplication {
                version: "2.0.0".into()
            }
            .risk(),
            CommandRisk::PrivilegedWrite
        );
        assert_eq!(
            AppCommand::RestartApplication.risk(),
            CommandRisk::PrivilegedWrite
        );
        assert_eq!(AppCommand::QuitApplication.risk(), CommandRisk::Destructive);
        assert_eq!(AppCommand::GetHelperStatus.risk(), CommandRisk::ReadOnly);
        assert_eq!(
            RuntimeCommand::SetMode {
                mode: RunMode::Global,
            }
            .risk(),
            CommandRisk::PrivilegedWrite
        );
    }

    #[test]
    fn system_proxy_write_variants_are_privileged() {
        for command in [
            SystemProxyCommand::SetEnabled { enabled: true },
            SystemProxyCommand::SetEnabled { enabled: false },
        ] {
            assert_eq!(command.risk(), CommandRisk::PrivilegedWrite);
        }
    }

    #[test]
    fn merge_commands_expose_risk_before_dispatch() {
        assert_eq!(AppCommand::GetMergeConfig.risk(), CommandRisk::ReadOnly);
        assert_eq!(
            AppCommand::GetMergedProfileYaml {
                id: ProfileId::parse("daily").unwrap(),
            }
            .risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            AppCommand::UpdateMergeConfig {
                yaml: "rules: []\n".into(),
            }
            .risk(),
            CommandRisk::LowRiskWrite
        );
        let daily = ProfileId::parse("daily").unwrap();
        assert_eq!(
            AppCommand::GetProfileMergeConfig { id: daily.clone() }.risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            AppCommand::PreviewProfileMergeConfig {
                id: daily.clone(),
                yaml: "rules: []\n".into(),
            }
            .risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            AppCommand::UpdateProfileMergeConfig {
                id: daily.clone(),
                yaml: "rules: []\n".into(),
            }
            .risk(),
            CommandRisk::LowRiskWrite
        );
        assert_eq!(
            AppCommand::SetMergeEnabled { enabled: false }.risk(),
            CommandRisk::LowRiskWrite
        );
        assert_eq!(
            AppCommand::SetProfileMergeEnabled {
                id: daily,
                enabled: true,
            }
            .risk(),
            CommandRisk::LowRiskWrite
        );
    }

    #[test]
    fn deserialization_cannot_bypass_profile_id_validation() {
        let error = serde_json::from_str::<ProfileId>(r#""../profile""#).unwrap_err();
        assert!(error.to_string().contains("profile id"));
    }

    #[test]
    fn accent_color_storage_is_compact_for_ipc_messages() {
        assert_eq!(std::mem::size_of::<AccentColor>(), 3);
        assert_eq!(std::mem::size_of::<Option<AccentColor>>(), 4);
    }

    #[test]
    fn accent_color_parse_and_serde_normalize_six_digit_hex_and_reject_invalid() {
        let parsed = AccentColor::parse("  #3B6cB7 ").unwrap();
        assert_eq!(parsed.rgb_u32(), 0x3b6cb7);
        assert_eq!(parsed.to_rgb(), (0x3b, 0x6c, 0xb7));
        assert_eq!(parsed.to_hex(), "#3b6cb7");
        assert_eq!(parsed.to_hex_upper(), "#3B6CB7");
        assert_eq!(parsed.to_string(), "#3b6cb7");
        assert_eq!(AccentColor::parse("3b6cb7").unwrap(), parsed);

        let black = AccentColor::parse("#000000").unwrap();
        assert_eq!(black.rgb_u32(), 0x000000);
        assert_eq!(black.to_hex(), "#000000");

        let encoded = serde_json::to_string(&parsed).unwrap();
        assert_eq!(encoded, "\"#3b6cb7\"");
        assert_eq!(
            serde_json::from_str::<AccentColor>(&encoded).unwrap(),
            parsed
        );
        assert_eq!(
            serde_json::from_str::<AccentColor>("\"3B6CB7\"").unwrap(),
            parsed
        );

        for invalid in [
            "",
            "#",
            "#fff",
            "fff",
            "#12345",
            "#1234567",
            "#12345678",
            "#gggggg",
            "+123456",
            "red",
        ] {
            assert_eq!(
                AccentColor::parse(invalid).unwrap_err().code,
                ErrorCode::InvalidInput,
                "invalid accent {invalid:?}"
            );
            assert!(
                serde_json::from_str::<AccentColor>(&serde_json::to_string(invalid).unwrap())
                    .is_err(),
                "serde should reject {invalid:?}"
            );
        }
    }

    #[test]
    fn legacy_application_settings_without_accent_color_defaults_to_none() {
        let legacy = serde_json::json!({
            "theme": "dark",
            "language": "zh-CN",
            "log_limit": 500
        });
        let decoded: ApplicationSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.accent_color, None);
        decoded.validate().unwrap();
    }

    #[test]
    fn settings_scope_reset_only_touches_its_own_fields() {
        let custom_accent = AccentColor::from_rgb_u32(0x3b6cb7);
        let mut settings = ApplicationSettings {
            theme: ThemePreference::Dark,
            accent_color: Some(custom_accent),
            language: "zh-CN".into(),
            log_limit: 1_000,
            ..ApplicationSettings::default()
        };
        settings.reset_scope(SettingsScope::Network);
        assert_eq!(settings.accent_color, Some(custom_accent));
        settings.reset_scope(SettingsScope::System);
        assert_eq!(settings.accent_color, Some(custom_accent));

        settings.log_limit = 1_000;
        settings.reset_scope(SettingsScope::Appearance);
        assert_eq!(settings.theme, ThemePreference::System);
        assert_eq!(settings.accent_color, None);
        assert_eq!(settings.language, "en");
        assert_eq!(settings.log_limit, 1_000);

        settings.reset_scope(SettingsScope::Network);
        assert_eq!(settings.log_limit, 1_000);

        settings.reset_scope(SettingsScope::System);
        assert_eq!(settings.log_limit, 500);
        assert_eq!(settings.theme, ThemePreference::System);
    }

    #[test]
    fn settings_language_must_be_embedded() {
        let mut settings = ApplicationSettings::default();
        for (code, _) in crate::i18n::supported_languages() {
            settings.language = code.into();
            assert!(settings.validate().is_ok(), "{code}");
        }
        settings.language = "not-embedded".into();
        assert_eq!(
            settings.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn legacy_login_settings_keep_opening_the_window() {
        let settings: ApplicationSettings =
            serde_json::from_str(r#"{"launch_at_login":true}"#).unwrap();
        assert!(settings.launch_at_login);
        assert!(!settings.launch_in_tray);
    }

    #[test]
    fn system_scope_reset_clears_launch_at_login_and_global_hotkey() {
        let mut settings = ApplicationSettings {
            launch_at_login: true,
            launch_in_tray: true,
            global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
            log_limit: 1_000,
            ..ApplicationSettings::default()
        };
        settings.reset_scope(SettingsScope::System);
        assert!(!settings.launch_at_login);
        assert!(!settings.launch_in_tray);
        assert_eq!(settings.global_hotkey, None);
    }

    #[test]
    fn global_hotkey_parse_normalizes_aliases_and_order() {
        let spec = GlobalHotkeySpec::parse("shift+command+v").unwrap();
        assert!(spec.modifiers.cmd_or_ctrl);
        assert!(spec.modifiers.shift);
        assert_eq!(spec.key, "V");
        assert_eq!(spec.normalized(), "CmdOrCtrl+Shift+V");
        assert_eq!(
            GlobalHotkeySpec::parse("Option+F5").unwrap().normalized(),
            "Alt+F5"
        );
        assert_eq!(
            GlobalHotkeySpec::parse("Control+Return")
                .unwrap()
                .normalized(),
            "Ctrl+Enter"
        );
        // 键名只能放在最后一个 token。
        assert_eq!(
            GlobalHotkeySpec::parse("V+Cmd+Shift").unwrap_err().code,
            ErrorCode::InvalidInput
        );
        // 相同快捷键的不同写法归一化后相等。
        assert_eq!(
            GlobalHotkeySpec::parse("Shift+Meta+Space").unwrap(),
            GlobalHotkeySpec::parse("shift+cmdorctrl+space").unwrap()
        );
    }

    #[test]
    fn global_hotkey_parse_rejects_invalid_input() {
        for value in [
            "",
            "   ",
            "CmdOrCtrl+",
            "+Shift+V",
            "CmdOrCtrl++V",
            "V",
            "Shift+Space+x",
            "CmdOrCtrl+Cmd+1",
            "CmdOrCtrl+F13",
            "CmdOrCtrl+SideButton",
            " CmdOrCtrl+V",
            "CmdOrCtrl+\nv",
        ] {
            assert_eq!(
                GlobalHotkeySpec::parse(value).unwrap_err().code,
                ErrorCode::InvalidInput,
                "value: {value:?}"
            );
        }
    }

    #[test]
    fn settings_validation_applies_global_hotkey_rules() {
        let mut settings = ApplicationSettings {
            global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
            ..ApplicationSettings::default()
        };
        settings.validate().unwrap();
        settings.global_hotkey = Some("not-a-hotkey".into());
        assert_eq!(
            settings.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );
        settings.global_hotkey = None;
        settings.validate().unwrap();
    }

    #[test]
    fn settings_transfer_commands_expose_risk_before_dispatch() {
        assert_eq!(
            AppCommand::PreviewApplicationSettingsImport {
                source: "/tmp/settings.json".into(),
            }
            .risk(),
            CommandRisk::ReadOnly
        );
        for command in [
            AppCommand::ExportApplicationSettings {
                destination: "/tmp/settings.json".into(),
            },
            AppCommand::ImportApplicationSettings {
                source: "/tmp/settings.json".into(),
            },
            AppCommand::ResetApplicationSettingsScope {
                scope: SettingsScope::Appearance,
            },
        ] {
            assert_eq!(command.risk(), CommandRisk::LowRiskWrite);
        }
    }

    #[test]
    fn node_delay_ref_parses_all_three_origins_and_preserves_colons_in_names() {
        assert_eq!(
            format_subscription_delay_ref("airport_main", "HK:01 · 443"),
            "sub:airport_main:HK:01 · 443"
        );
        assert_eq!(
            parse_node_delay_ref("manual:nd_abc123").unwrap(),
            NodeDelayTargetRef::Manual {
                node_id: "nd_abc123".into(),
            }
        );
        assert_eq!(
            parse_node_delay_ref("sub:airport_main:HK:01 · 443").unwrap(),
            NodeDelayTargetRef::Subscription {
                profile_id: ProfileId::parse("airport_main").unwrap(),
                selector: "HK:01 · 443".into(),
            }
        );
        assert_eq!(
            parse_node_delay_ref("provider:airport_main:hk-pool:HK:01").unwrap(),
            NodeDelayTargetRef::Provider {
                profile_id: ProfileId::parse("airport_main").unwrap(),
                provider: "hk-pool".into(),
                proxy: "HK:01".into(),
            }
        );
        for invalid in [
            "",
            "   ",
            "manual:",
            "sub:airport_main",
            "sub:airport_main:",
            "sub:bad/id:HK",
            "provider:airport_main:hk-pool",
            "provider:airport_main:hk-pool:",
            "provider:airport_main::HK",
            "unknown:abc",
            "manual:nd_1\n",
        ] {
            assert_eq!(
                parse_node_delay_ref(invalid).unwrap_err().code,
                ErrorCode::InvalidInput,
                "invalid ref should be rejected: {invalid:?}"
            );
        }
    }
}
