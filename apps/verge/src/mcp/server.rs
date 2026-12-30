use std::collections::BTreeMap;
use std::sync::Arc;

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    handler::server::tool::schema_for_type,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
        GetPromptRequestParams, GetPromptResponse, GetPromptResult, Implementation,
        ListPromptsResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams, Prompt,
        PromptArgument, PromptMessage, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, Role, ServerCapabilities, ServerConfig,
        Tool, ToolAnnotations,
    },
    service::RequestContext,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{
    cli::ops::{
        DEFAULT_CONNECTIONS_LIMIT, DEFAULT_LOGS_LIMIT, DEFAULT_RULES_LIMIT, parse_run_mode,
    },
    domain::{AppError, ErrorCode, McpAuthKind, McpCallKind},
};

use super::{
    backend::{
        McpAddRuleOutput, McpAppSettingsOutput, McpAppUpdateStatusOutput, McpAutomationOutput,
        McpBackend, McpCloseConnectionsOutput, McpComposeProfileOutput, McpConnectionsOutput,
        McpCreateLocalProfileOutput, McpDelayTestOutput, McpDeleteProfileOutput,
        McpDiagnosticsReportOutput, McpDoctorOutput, McpExplainRuleOutput, McpFailoverPolicyPatch,
        McpGlobalLayersOutput, McpGroupDelayOutput, McpLogsOutput, McpMergeApplyOutput,
        McpMergePreviewOutput, McpMergedProfilePreviewOutput, McpNetworkScene, McpNodeDeleteOutput,
        McpNodeProbeIpInput, McpNodeProbeIpOutput, McpNodeSetHiddenOutput, McpNodeUpsertInput,
        McpNodeUpsertOutput, McpNodesListOutput, McpPipelineGetOutput, McpPipelineMutationOutput,
        McpPipelinePreviewOutput, McpPreviewScriptOutput, McpProfileDetailOutput,
        McpProfilesOutput, McpProxiesOutput, McpRevertChangeOutput, McpRevertFailoverOutput,
        McpRulesOutput, McpSelectFastestProxyOutput, McpSelectProxyOutput, McpSetModeOutput,
        McpSetScriptOutput, McpStatusOutput, McpSwitchProfileOutput, McpSystemProxyOutput,
        McpTailRemoteTarget, McpTailscaleStatusOutput, McpTapBreakpointRule, McpTapComposeInput,
        McpTapComposeOutput, McpTapConfigOutput, McpTapControlOutput, McpTapFlowSummary,
        McpTapFlowsOutput, McpTapInspectFlowOutput, McpTapRuleGroup, McpTapRulesetOutput,
        McpTapStatusOutput, McpTapUpdateRulesInput, McpTapUpdateRulesOutput,
        McpTapUpdateScopeInput, McpTapUpdateScopeOutput, McpUpdateAppSettingsInput,
        McpUpdateAppSettingsOutput, McpUpdateAutomationInput, McpUpdateAutomationOutput,
        McpUpdateGeoDataOutput, McpUpdateNetworkSettingsInput, McpUpdateNetworkSettingsOutput,
        McpUpdateProfileMetaOutput, McpUpdateProfileOutput, McpUpdateProfileYamlOutput,
        McpUpdateSystemProxyInput, McpUpdateSystemProxyOutput, McpUpdateTailscaleSettingsInput,
        McpUpdateTailscaleSettingsOutput,
    },
    state::{AuthContext, McpSharedState},
};

pub const RESOURCE_STATUS_URI: &str = "verge://status";
pub const RESOURCE_PROXIES_URI: &str = "verge://proxies";
pub const RESOURCE_DIAGNOSTICS_URI: &str = "verge://diagnostics/latest";
pub const RESOURCE_RULES_SUMMARY_URI: &str = "verge://rules/summary";

pub const PROMPT_DIAGNOSE_WEBSITE: &str = "diagnose_website";
pub const PROMPT_PICK_BEST_NODE: &str = "pick_best_node";
pub const PROMPT_ROUTE_DOMAIN: &str = "route_domain";
pub const PROMPT_EDIT_PROFILE_SCRIPT: &str = "edit_profile_script";
pub const PROMPT_ADD_CUSTOM_NODES: &str = "add_custom_nodes";
pub const PROMPT_CONFIGURE_NETWORK_SAFELY: &str = "configure_network_safely";

pub fn is_write_tool(name: &str) -> bool {
    matches!(
        name,
        "verge_set_mode"
            | "verge_select_proxy"
            | "verge_select_fastest_proxy"
            | "verge_close_connections"
            | "verge_switch_profile"
            | "verge_update_profile"
            | "verge_add_rule"
            | "verge_merge_apply"
            | "verge_pipeline_upsert_step"
            | "verge_pipeline_remove_step"
            | "verge_pipeline_reorder"
            | "verge_node_upsert"
            | "verge_node_set_hidden"
            | "verge_node_delete"
            | "verge_node_probe_ip"
            | "verge_compose_profile"
            | "verge_create_local_profile"
            | "verge_update_profile_yaml"
            | "verge_set_profile_script"
            | "verge_set_global_script"
            | "verge_update_profile_meta"
            | "verge_delete_profile"
            | "verge_update_network_settings"
            | "verge_revert_last_change"
            | "verge_update_system_proxy"
            | "verge_update_automation"
            | "verge_revert_failover"
            | "verge_update_tailscale_settings"
            | "verge_update_app_settings"
            | "verge_update_geodata"
            | "tap_update_scope"
            | "tap_control"
            | "tap_update_rules"
            | "tap_compose"
    )
}

#[derive(Clone)]
pub struct VergeMcpHandler {
    state: Arc<McpSharedState>,
    backend: Arc<dyn McpBackend>,
    tools: Arc<Vec<Tool>>,
}

impl VergeMcpHandler {
    pub fn new(state: Arc<McpSharedState>, backend: Arc<dyn McpBackend>) -> Self {
        Self {
            state,
            backend,
            tools: Arc::new(build_tools()),
        }
    }

    fn auth_from_context(&self, context: &RequestContext<RoleServer>) -> AuthContext {
        context
            .extensions
            .get::<http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<AuthContext>())
            .cloned()
            .unwrap_or(AuthContext {
                client_id: None,
                client_name: "Unknown Client".into(),
                auth_kind: McpAuthKind::StaticToken,
                scopes: Vec::new(),
                token_has_write: false,
                effective_write: false,
                global_access_mode: self.state.settings().access_mode,
                token_sha256: String::new(),
                listener_generation: 0,
            })
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ConnectionsArgs {
    /// Case-insensitive substring filter on host or destination.
    host: Option<String>,
    /// Case-insensitive substring filter on proxy chain entries.
    chain: Option<String>,
    /// Maximum number of connections to return (1..=500, default 50).
    limit: Option<usize>,
    /// Include recently closed connections from daemon memory (default false).
    #[serde(default)]
    include_closed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RulesArgs {
    /// Case-insensitive substring filter on rule type, payload, or target proxy.
    query: Option<String>,
    /// Maximum number of rules to return (1..=2000, default 100).
    limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LogsArgs {
    /// app (Verge), mihomo (proxy core), or tap (capture service). Omit for App + Mihomo.
    source: Option<crate::domain::LogSource>,
    /// Minimum log level: debug, info, warning, or error.
    level: Option<String>,
    /// Maximum number of recent redacted log entries (1..=500, default 50).
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DelayTestArgs {
    /// Exact proxy node name to test.
    proxy: String,
    /// Optional probe URL (default https://www.gstatic.com/generate_204).
    url: Option<String>,
    /// Optional probe timeout in milliseconds (100..=30000, default 5000).
    timeout_ms: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GroupDelayArgs {
    /// Proxy group name to benchmark.
    group: String,
    /// Optional probe URL (default https://www.gstatic.com/generate_204).
    url: Option<String>,
    /// Optional probe timeout in milliseconds (100..=30000, default 5000).
    timeout_ms: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExplainRuleArgs {
    /// Domain, URL, IPv4, or IPv6 target (optional port).
    target: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct MergeYamlArgs {
    /// A `pipeline.yaml` v1 document (`version: 1` and `steps`) or allowed raw Clash/Mihomo YAML overrides.
    yaml: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetModeArgs {
    /// Target Mihomo run mode: rule, global, or direct.
    mode: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectProxyArgs {
    /// Selector proxy group name.
    group: String,
    /// Target proxy node name within the group.
    proxy: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectFastestProxyArgs {
    /// Selector proxy group name.
    group: String,
    /// Re-run live latency probes before selecting (default true).
    retest: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CloseConnectionsArgs {
    /// Exact connection ID to close.
    id: Option<String>,
    /// Case-insensitive substring matched against connection host/destination.
    host: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SwitchProfileArgs {
    /// Target profile ID.
    profile_id: Option<String>,
    /// Target profile display name (used when profile_id is omitted).
    name: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateProfileArgs {
    /// Remote subscription profile ID to refresh; defaults to the currently active profile.
    profile_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddRuleArgs {
    /// Rule specification, e.g. `DOMAIN-SUFFIX,github.com,PROXY` or `IP-CIDR,1.1.1.1/32,DIRECT,no-resolve`.
    rule: String,
    /// When true, validate and preview the resulting merge YAML without saving.
    dry_run: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PipelineGetArgs {
    /// Pipeline scope: "global" or "profile".
    scope: String,
    /// Target profile ID when scope is "profile" (defaults to the active profile if omitted; must be omitted when scope is "global").
    profile_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PipelineUpsertStepArgs {
    /// Pipeline scope: "global" or "profile".
    scope: String,
    /// Target profile ID when scope is "profile" (defaults to the active profile if omitted; must be omitted when scope is "global").
    profile_id: Option<String>,
    /// Structured pipeline.yaml v1 step object (`{ id, name, enabled, [on-missing], op, with }`) using kebab-case ops (`proxy-node`, `chain-provider`, `upsert-group`, `filter-group`, `prepend-rules`, `append-rules`, `remove-rules`, `raw-yaml`, `js` with `code` or existing scoped `file`).
    #[schemars(with = "crate::config::pipeline::PipelineStep")]
    step: Value,
    /// Optional 0-based target index to insert or move the step to.
    position: Option<usize>,
    /// Optional optimistic-concurrency revision hash returned by `verge_pipeline_get`; write is rejected with Conflict if the pipeline changed since that revision.
    expected_revision: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PipelineRemoveStepArgs {
    /// Pipeline scope: "global" or "profile".
    scope: String,
    /// Target profile ID when scope is "profile" (defaults to the active profile if omitted; must be omitted when scope is "global").
    profile_id: Option<String>,
    /// Unique `id` of the step to remove.
    step_id: String,
    /// Optional optimistic-concurrency revision hash returned by `verge_pipeline_get`.
    expected_revision: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PipelineReorderArgs {
    /// Pipeline scope: "global" or "profile".
    scope: String,
    /// Target profile ID when scope is "profile" (defaults to the active profile if omitted; must be omitted when scope is "global").
    profile_id: Option<String>,
    /// Exact permutation of all existing step IDs in the desired execution order.
    step_ids: Vec<String>,
    /// Optional optimistic-concurrency revision hash returned by `verge_pipeline_get`.
    expected_revision: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PipelinePreviewArgs {
    /// Pipeline scope: "global" or "profile".
    scope: String,
    /// Target profile ID (when scope is "profile", defaults to active profile if omitted; when scope is "global", optionally chooses which profile to compile against).
    profile_id: Option<String>,
    /// Candidate `pipeline.yaml` v1 document (mutually exclusive with `steps`).
    pipeline_yaml: Option<String>,
    /// Candidate ordered array of `pipeline.yaml` v1 step objects (mutually exclusive with `pipeline_yaml`).
    #[schemars(with = "Option<Vec<crate::config::pipeline::PipelineStep>>")]
    steps: Option<Vec<Value>>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodesListArgs {
    /// Node origin filter: "all" (default), "manual", "subscription", or "provider".
    source: Option<String>,
    /// Optional profile ID filter for "subscription" or "provider" nodes.
    profile_id: Option<String>,
    /// Include hidden nodes (`hidden: true` or listed in `hidden_refs`). Defaults to false.
    include_hidden: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodeUpsertArgs {
    /// Omit to create new manual node(s) (8 lowercase hex digits); provide an existing `node_id` to update a single node in place (preserving `node_id` across password/session rotations). Rejected when `yaml` defines multiple proxy entries.
    node_id: Option<String>,
    /// Optional human-readable display name for single-node upsert. Pass empty string "" to clear and use runtime `PROTO · server:port`. Rejected when `yaml` defines multiple proxy entries (set per-node `name` in YAML or omit `display_name`).
    display_name: Option<String>,
    /// Optional node tags (deduplicated, trimmed). Applied to every imported node on batch YAML creation; omit when updating a single node to keep existing tags.
    tags: Option<Vec<String>>,
    /// Single proxy share URI (`socks5://`, `vless://`, `ss://`). Mutually exclusive with `yaml` and `proxy`.
    uri: Option<String>,
    /// Native Mihomo proxy YAML: accepts a single proxy mapping, a bare YAML sequence (`- type: ...`), or a `{ proxies: [...] }` list. Multi-entry YAML validates upfront and imports atomically (single disk write, single revision bump, single Undo snapshot; duplicate content creates distinct nodes). Mutually exclusive with `uri` and `proxy`.
    yaml: Option<String>,
    /// Structured Mihomo single proxy mapping object (`type`, `server`, `port`, credentials, etc.). Mutually exclusive with `uri` and `yaml`. Keep `[REDACTED]` on unchanged credentials for same destination to auto-preserve secrets.
    proxy: Option<Value>,
    /// Optional optimistic-concurrency revision returned by `verge_nodes_list`; write is rejected with Conflict on mismatch.
    expected_revision: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodeSetHiddenArgs {
    /// Manual or subscription node ID (8 lowercase hex digits) to hide or unhide. Mutually exclusive with `node_ref`.
    node_id: Option<String>,
    /// Non-manual node reference (`sub:<profile_id>:<node_id>` or `provider:<profile_id>:<provider>:<name>`) to hide or unhide. Mutually exclusive with `node_id`.
    node_ref: Option<String>,
    /// Target hidden state (`true` to hide, `false` to show).
    hidden: bool,
    /// Optional optimistic-concurrency revision returned by `verge_nodes_list`.
    expected_revision: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodeDeleteArgs {
    /// Manual node ID (8 lowercase hex digits) to delete. Blocked with full reference list if referenced by any enabled or disabled pipeline.
    node_id: String,
    /// Optional optimistic-concurrency revision returned by `verge_nodes_list`.
    expected_revision: Option<u64>,
    /// Set true only after the user explicitly confirms deleting the unreferenced manual node; when omitted or false, returns a confirmation preview without deleting.
    confirmed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NodeProbeIpArgs {
    /// Manual or subscription node IDs (8-char hex pool IDs) to probe via an isolated ephemeral `verge-mihomo` process (combined batch limit: 24 targets per call).
    node_ids: Option<Vec<String>>,
    /// Node references (`manual:<id>` or `sub:<profile_id>:<id>`) to probe (combined batch limit: 24 targets per call). Read-only `provider:...` refs are rejected.
    node_refs: Option<Vec<String>>,
    /// Optional ordered dialer pool node IDs `[entry, ..., immediate_dialer]` overriding the target's native/composed `dialer-proxy` chain (`[]` probes direct without dialers). Omit to respect the target's existing composed or native chain.
    dialers: Option<Vec<String>>,
    /// Optional profile ID for compiled manual-node `dialer-proxy` chains when `dialers` is omitted. Subscription nodes always use the original `source.yaml` proxies.
    profile_id: Option<String>,
    /// Optional per-node probe timeout in seconds (clamped to 5..=30, default 15).
    timeout_secs: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ComposeProfileArgs {
    /// Existing Composed profile ID to overwrite; omit to allocate a fresh profile.
    profile_id: Option<String>,
    /// Display name for the Composed profile.
    name: String,
    /// Deterministic composition recipe (fixed manual nodes, dynamic static source.yaml sources, groups, offline rule suite).
    recipe: crate::domain::ComposedRecipe,
    /// When true, generate the YAML without saving or reloading Mihomo.
    dry_run: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProfileDetailArgs {
    /// Target profile ID (supports both active and inactive profiles; defaults to active profile when omitted along with name).
    profile_id: Option<String>,
    /// Target profile display name (used when profile_id is omitted).
    name: Option<String>,
    /// Optional top-level YAML key (e.g. "proxies", "proxy-groups", "rules", "dns") to filter the returned redacted YAML (still subject to max_chars; check yaml_truncated and total_yaml_chars).
    section: Option<String>,
    /// Optional maximum character cap for returned redacted YAML (min 1024, default 65536, max 262144).
    max_chars: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewScriptArgs {
    /// Script scope: "profile" or "global".
    scope: String,
    /// Target profile ID (required when scope is "profile"; optional when scope is "global" to choose which profile to test against).
    profile_id: Option<String>,
    /// Candidate JavaScript transform defining `function main(config, profileName, context)`.
    script: String,
    /// Whether the candidate script should be simulated as enabled (default true; pass false to preview disabling it).
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateLocalProfileArgs {
    /// Display name for the new local profile.
    name: String,
    /// Full Clash/Mihomo YAML configuration mapping.
    yaml: String,
    /// When true, switch to and activate the newly created profile immediately (default false).
    activate: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateProfileYamlArgs {
    /// Target profile ID (supports both active and inactive profiles).
    profile_id: String,
    /// Replacement Clash/Mihomo YAML document. Keep `[REDACTED]` / `[REDACTED_URL]` on unchanged existing nodes, providers, or sensitive keys to auto-preserve their real credentials on disk; supply real credentials for any newly added or renamed entries (unresolved placeholders are rejected).
    yaml: String,
    /// Must be true to overwrite a remote subscription profile's YAML directly; omit or false to receive soft guidance recommending a profile script instead.
    allow_remote_overwrite: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetProfileScriptArgs {
    /// Target profile ID (supports both active and inactive profiles).
    profile_id: String,
    /// JavaScript transform defining `function main(config, profileName, context)`.
    script: String,
    /// Set true to enable the script, or false to disable it while retaining the draft.
    enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetGlobalScriptArgs {
    /// Global JavaScript transform defining `function main(config, profileName, context)`.
    script: String,
    /// Set true to enable the global script, or false to disable it while retaining the draft.
    enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateProfileMetaArgs {
    /// Target profile ID.
    profile_id: String,
    /// Optional new display name.
    name: Option<String>,
    /// Optional automatic subscription update toggle (remote profiles only).
    auto_update_enabled: Option<bool>,
    /// Optional automatic update interval in minutes (remote profiles only; enables interval updates).
    update_interval_minutes: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteProfileArgs {
    /// Target profile ID to permanently delete (cannot delete the currently active profile).
    profile_id: String,
    /// Set true only after the user explicitly confirms permanent deletion in chat; when omitted or false, returns a destructive impact preview without deleting.
    confirmed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateNetworkSettingsArgs {
    /// Mixed HTTP/SOCKS listen port (1..=65535). High-impact: may interrupt active connections.
    mixed_port: Option<u16>,
    /// Allow LAN devices to connect to the local proxy port.
    allow_lan: Option<bool>,
    /// Enable IPv6 handling in Mihomo.
    ipv6: Option<bool>,
    /// Enable unified delay calculation.
    unified_delay: Option<bool>,
    /// Mihomo log level: silent, error, warning, info, or debug.
    log_level: Option<String>,
    /// Toggle OS system proxy. High-impact: may briefly interrupt active connections or this MCP session.
    system_proxy_enabled: Option<bool>,
    /// Toggle TUN virtual interface. High-impact: may briefly interrupt active connections or this MCP session.
    tun_enabled: Option<bool>,
    /// Toggle Verge DNS override layer. High-impact: changes system DNS resolution.
    dns_override_enabled: Option<bool>,
    /// Optional inner YAML mapping for Mihomo `dns` section (without outer `dns:` key).
    dns_yaml: Option<String>,
    /// Set true only after presenting the impact preview and getting explicit user confirmation for high-impact connectivity changes. Low-risk changes (log_level, unified_delay) apply directly.
    confirmed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RevertLastChangeArgs {
    /// Optional snapshot ID to revert; defaults to the most recent AI change in the bounded 5-snapshot ring buffer.
    snapshot_id: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateSystemProxyArgs {
    /// Toggle OS system proxy on or off. High-impact: requires confirmed=true after user confirmation.
    enabled: Option<bool>,
    /// Proxy host IP or hostname (default 127.0.0.1). High-impact: requires confirmed=true when changed.
    host: Option<String>,
    /// Replace the entire custom bypass list (mutually exclusive with add_bypass / remove_bypass). Clearing a non-empty list requires confirmed=true.
    bypass: Option<Vec<String>>,
    /// Incrementally append custom bypass entries without clearing existing ones (mutually exclusive with bypass). Low-risk: applies directly.
    add_bypass: Option<Vec<String>>,
    /// Incrementally remove specific custom bypass entries (mutually exclusive with bypass). Low-risk: applies directly.
    remove_bypass: Option<Vec<String>>,
    /// Prepend Verge's default local/LAN bypass list. Setting to false is high-impact and requires confirmed=true.
    use_default_bypass: Option<bool>,
    /// Validate bypass entries against standard host/CIDR/wildcard syntax.
    validate_bypass: Option<bool>,
    /// Toggle PAC auto-proxy mode instead of manual HTTP/HTTPS/SOCKS proxy. High-impact: requires confirmed=true when changed.
    pac_mode: Option<bool>,
    /// Custom PAC JavaScript template (supports %proxy_host% and %mixed-port%). High-impact: requires confirmed=true when changed.
    pac_script: Option<String>,
    /// Enable background system proxy guard to restore unexpected external changes. Low-risk: applies directly.
    guard_enabled: Option<bool>,
    /// System proxy guard polling interval in seconds (1..=86400). Low-risk: applies directly.
    guard_interval_secs: Option<u64>,
    /// Set true only after showing the returned impact preview to the user for high-impact changes (enabled, host, pac_mode, pac_script, use_default_bypass=false, or clearing bypass).
    confirmed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateAutomationArgs {
    /// Toggle Network Doctor background observation.
    observe_enabled: Option<bool>,
    /// Toggle active connectivity probes in Network Doctor / smart failover.
    active_probes_enabled: Option<bool>,
    /// Partial update for smart failover policy (`enabled`, `target_groups`, `failure_threshold`, `cooldown_secs`).
    failover_policy: Option<McpFailoverPolicyPatch>,
    /// Replace the entire network scenes list (max 32 rules; mutually exclusive with upsert_scene / delete_scene_id).
    network_scenes: Option<Vec<McpNetworkScene>>,
    /// Add or update a single network scene by `id` without touching other scenes (mutually exclusive with network_scenes).
    upsert_scene: Option<McpNetworkScene>,
    /// Delete a single network scene by `id` without touching other scenes (mutually exclusive with network_scenes).
    delete_scene_id: Option<String>,
    /// Set true only after presenting the impact warning to the user when adding or modifying a network scene whose action sets `system_proxy`.
    confirmed: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RevertFailoverArgs {
    /// Failover event ID from `verge_get_automation` or `verge_doctor` to revert back to its original node.
    event_id: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateTailscaleSettingsArgs {
    /// Enable or disable Verge's managed Tailscale outbound. High-impact: requires confirmed=true (first-time sign-in requires browser authentication in Verge Settings).
    enabled: Option<bool>,
    /// Tailscale device hostname label (1..=63 ASCII letters/digits/hyphens).
    hostname: Option<String>,
    /// Route Tailscale CGNAT IPs (100.64.0.0/10) through Tailscale.
    route_ips: Option<bool>,
    /// Enable MagicDNS resolution for Tailnet hosts.
    magic_dns: Option<bool>,
    /// CIDR subnets accepted and routed through Tailscale (e.g. `["10.10.0.0/16"]`).
    subnets: Option<Vec<String>>,
    /// Tailnet IPv4 exit node (e.g. `"100.64.1.1"`), or empty string `""` to clear. High-impact: requires confirmed=true when changed.
    exit_node: Option<String>,
    /// Set true to clear the configured exit node (mutually exclusive with a non-empty exit_node). High-impact when clearing an active exit node.
    clear_exit_node: Option<bool>,
    /// Set true only after presenting the impact warning to the user for toggling `enabled` or changing `exit_node`.
    confirmed: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateAppSettingsArgs {
    /// UI theme preference: `"system"`, `"light"`, or `"dark"`.
    theme: Option<String>,
    /// UI language locale (e.g. `"en"`, `"zh-CN"`).
    language: Option<String>,
    /// GUI log viewer ring limit (100..=5000).
    log_limit: Option<u16>,
    /// Global show/hide window hotkey (e.g. `"CmdOrCtrl+Shift+V"`), or empty string `""` to disable.
    global_hotkey: Option<String>,
    /// Set true to clear/disable the global hotkey (mutually exclusive with a non-empty global_hotkey).
    clear_global_hotkey: Option<bool>,
    /// Saved TailRemote HTTPS `.ts.net` desktop bookmarks (up to 64 entries).
    tailremote_targets: Option<Vec<McpTailRemoteTarget>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateGeoDataArgs {
    /// Geo database kind to download and reload: `"geoip"`, `"geosite"`, or `"country"`.
    kind: String,
    /// Set true only after informing the user that updating GeoData reloads Mihomo core and may briefly interrupt connections.
    confirmed: Option<bool>,
}

const DEFAULT_TAP_FLOWS_LIMIT: usize = 50;
const MAX_TAP_FLOWS_LIMIT: usize = 100;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapListFlowsArgs {
    /// From tap_status. Required for temporary captures.
    instance_id: Option<String>,
    /// Maximum number of flows to return (default 50, range 1..=100).
    limit: Option<usize>,
    /// Pagination cursor from a previous `next_cursor`.
    cursor: Option<i64>,
    /// Optional host substring filter.
    host: Option<String>,
    /// Optional flow kind filter: `"errors"`, `"matched"`, `"sse"`, or `"api"`.
    kind: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapGetFlowArgs {
    /// From tap_status. Required for temporary captures.
    instance_id: Option<String>,
    /// Flow ID returned by `tap_list_flows` or `tap_search_flows`.
    id: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapSearchFlowsArgs {
    /// From tap_status. Required for temporary captures.
    instance_id: Option<String>,
    /// Non-empty host substring to match against captured flows.
    host: String,
    /// Maximum number of flows to return (default 50, range 1..=100).
    limit: Option<usize>,
    /// Pagination cursor from a previous `next_cursor`.
    cursor: Option<i64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapUpdateScopeArgs {
    /// Domains or wildcard suffixes (e.g. `api.example.com`, `*.example.net`) to add incrementally.
    add_domains: Option<Vec<String>>,
    /// Domains to remove incrementally from the capture scope.
    remove_domains: Option<Vec<String>>,
    /// Process names (e.g. `curl`, `Google Chrome`) to add incrementally.
    add_processes: Option<Vec<String>>,
    /// Process names to remove incrementally from the capture scope.
    remove_processes: Option<Vec<String>>,
    /// Bypass hosts (skip TLS decryption) to add incrementally.
    add_bypass_hosts: Option<Vec<String>>,
    /// Bypass hosts to remove incrementally.
    remove_bypass_hosts: Option<Vec<String>>,
    /// Capture scope mode: `"targeted"` or `"all_http"`. Switching to `"all_http"` requires `confirmed: true`.
    scope_mode: Option<String>,
    /// Upstream mode after decryption: `"mihomo_loopback"` (default) or `"direct"`.
    upstream_mode: Option<String>,
    /// Whether to reject UDP/443 QUIC for captured targets so clients fall back to HTTPS/TCP.
    block_quic: Option<bool>,
    /// Local SQLite capture cache size in MB (16..=10240).
    storage_mb: Option<u32>,
    /// Must be `true` when switching `scope_mode` from `"targeted"` to `"all_http"`.
    confirmed: Option<bool>,
}

use super::backend::TapControlArgs;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapGetRulesArgs {
    /// Include rule operators with all arguments removed.
    #[serde(default)]
    include_operations: bool,
    /// Include variable names only. All values stay masked.
    #[serde(default)]
    include_value_names: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapUpdateRulesArgs {
    /// Full list of Whistle rule groups `{ id, name, enabled, source }` to apply.
    groups: Vec<McpTapRuleGroup>,
    /// Optional named Whistle values map (`{ key: value }`).
    values: Option<BTreeMap<String, String>>,
    /// Optional list of breakpoint rules `{ id, pattern, stage: "request" | "response", enabled }`.
    breakpoints: Option<Vec<McpTapBreakpointRule>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TapComposeArgs {
    /// Target `http://` or `https://` URL to send through the MitM capture proxy.
    url: String,
    /// Optional HTTP method (default `"GET"`).
    method: Option<String>,
    /// Optional HTTP request headers (`{ name: [values...] }`).
    headers: Option<BTreeMap<String, Vec<String>>>,
    /// Optional request body string.
    body: Option<String>,
    /// Must be `true` to confirm sending the request through the capture chain.
    confirmed: Option<bool>,
}
fn read_annotations(title: &str, open_world: bool) -> ToolAnnotations {
    ToolAnnotations::with_title(title)
        .read_only(true)
        .destructive(false)
        .idempotent(true)
        .open_world(open_world)
}

fn write_annotations(
    title: &str,
    destructive: bool,
    idempotent: bool,
    open_world: bool,
) -> ToolAnnotations {
    ToolAnnotations::with_title(title)
        .read_only(false)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(open_world)
}

fn build_tools() -> Vec<Tool> {
    vec![
        Tool::new(
            "verge_status",
            "Get Verge core status, Mihomo version, app version, helper_status, data directory, redacted external_controller summary (never exposes secret), run mode, listen ports, system proxy/TUN status, and active profile summary.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpStatusOutput>()
        .annotate(read_annotations("Verge Status", false)),
        Tool::new(
            "verge_proxies",
            "List all Mihomo proxy groups, currently selected nodes, and latest node latency snapshots.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpProxiesOutput>()
        .annotate(read_annotations("Verge Proxies", false)),
        Tool::new(
            "verge_connections",
            "List active Mihomo connections with optional host, proxy chain, limit, and include_closed filters.",
            schema_for_type::<ConnectionsArgs>(),
        )
        .with_output_schema::<McpConnectionsOutput>()
        .annotate(read_annotations("Verge Connections", false)),
        Tool::new(
            "verge_rules",
            "List active Mihomo routing rules with optional substring query and limit.",
            schema_for_type::<RulesArgs>(),
        )
        .with_output_schema::<McpRulesOutput>()
        .annotate(read_annotations("Verge Rules", false)),
        Tool::new(
            "verge_logs",
            "Read recent redacted logs. Set source to app, mihomo, or tap. Omit source for App and Mihomo together.",
            schema_for_type::<LogsArgs>(),
        )
        .with_output_schema::<McpLogsOutput>()
        .annotate(read_annotations("Verge Logs", false)),
        Tool::new(
            "verge_doctor",
            "Inspect local Network Doctor status, latest health report, static runtime YAML audit, and smart failover history.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpDoctorOutput>()
        .annotate(read_annotations("Verge Network Doctor", false)),
        Tool::new(
            "verge_tailscale_status",
            "Inspect Verge Tailscale routing/connection status and full persisted Tailscale settings (`enabled`, `hostname`, `route_ips`, `magic_dns`, `subnets`, `exit_node`) even when disabled (never exposes auth keys).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpTailscaleStatusOutput>()
        .annotate(read_annotations("Verge Tailscale Status", false)),
        Tool::new(
            "verge_profiles",
            "List saved Verge profile summaries including id, name, type, active state, updated_at, and rule/proxy-group counts (never exposes subscription URLs or headers).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpProfilesOutput>()
        .annotate(read_annotations("Verge Profiles", false)),
        Tool::new(
            "verge_delay_test",
            "Measure HTTP latency for a single Mihomo proxy node.",
            schema_for_type::<DelayTestArgs>(),
        )
        .with_output_schema::<McpDelayTestOutput>()
        .annotate(read_annotations("Test Node Delay", true)),
        Tool::new(
            "verge_test_group_delay",
            "Benchmark all proxy nodes in a proxy group and return latency results sorted fastest-first.",
            schema_for_type::<GroupDelayArgs>(),
        )
        .with_output_schema::<McpGroupDelayOutput>()
        .annotate(read_annotations("Test Group Delay", true)),
        Tool::new(
            "verge_explain_rule",
            "Simulate deterministic local rule matching against active Mihomo rules for a domain, URL, or IP.",
            schema_for_type::<ExplainRuleArgs>(),
        )
        .with_output_schema::<McpExplainRuleOutput>()
        .annotate(read_annotations("Explain Rule", false)),
        Tool::new(
            "verge_merge_preview",
            "Preview a redacted diff of changed top-level keys on the active profile for a `pipeline.yaml` v1 document or allowed raw Clash/Mihomo YAML overrides without saving.",
            schema_for_type::<MergeYamlArgs>(),
        )
        .with_output_schema::<McpMergePreviewOutput>()
        .annotate(read_annotations("Preview Merge Config", false)),
        Tool::new(
            "verge_run_diagnostics",
            "Run a read-only full Network Doctor diagnostic check and return structured findings, probe results, and actionable suggestions.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpDiagnosticsReportOutput>()
        .annotate(read_annotations("Run Network Diagnostics", true)),
        Tool::new(
            "verge_set_mode",
            "Switch Mihomo run mode between rule, global, and direct.",
            schema_for_type::<SetModeArgs>(),
        )
        .with_output_schema::<McpSetModeOutput>()
        .annotate(write_annotations("Set Run Mode", false, true, false)),
        Tool::new(
            "verge_select_proxy",
            "Switch a Mihomo selector proxy group to a specific proxy node.",
            schema_for_type::<SelectProxyArgs>(),
        )
        .with_output_schema::<McpSelectProxyOutput>()
        .annotate(write_annotations("Select Proxy Node", false, true, false)),
        Tool::new(
            "verge_select_fastest_proxy",
            "Test or inspect node latencies in a selector proxy group and automatically switch to the fastest reachable node.",
            schema_for_type::<SelectFastestProxyArgs>(),
        )
        .with_output_schema::<McpSelectFastestProxyOutput>()
        .annotate(write_annotations("Select Fastest Proxy", false, false, true)),
        Tool::new(
            "verge_close_connections",
            "Close a specific connection by ID or close connections matching a host substring (at least one filter is required).",
            schema_for_type::<CloseConnectionsArgs>(),
        )
        .with_output_schema::<McpCloseConnectionsOutput>()
        .annotate(write_annotations("Close Connections", true, true, false)),
        Tool::new(
            "verge_switch_profile",
            "Switch the active Verge profile by profile_id or name.",
            schema_for_type::<SwitchProfileArgs>(),
        )
        .with_output_schema::<McpSwitchProfileOutput>()
        .annotate(write_annotations("Switch Profile", false, true, false)),
        Tool::new(
            "verge_update_profile",
            "Refresh a remote subscription profile (or the active profile when omitted) without deleting or exposing subscription credentials.",
            schema_for_type::<UpdateProfileArgs>(),
        )
        .with_output_schema::<McpUpdateProfileOutput>()
        .annotate(write_annotations("Update Remote Profile", false, true, true)),
        Tool::new(
            "verge_add_rule",
            "Safely prepend or update a pinned routing rule (DOMAIN, DOMAIN-SUFFIX, IP-CIDR, IP-CIDR6) with Mihomo validation and rollback protection.",
            schema_for_type::<AddRuleArgs>(),
        )
        .with_output_schema::<McpAddRuleOutput>()
        .annotate(write_annotations("Add Pinned Rule", false, true, false)),
        Tool::new(
            "verge_merge_apply",
            "Validate and atomically apply a `pipeline.yaml` v1 document or allowed raw Clash/Mihomo YAML overrides with automatic rollback. Listeners, DNS, TUN, and external-controller changes are strictly blocked.",
            schema_for_type::<MergeYamlArgs>(),
        )
        .with_output_schema::<McpMergeApplyOutput>()
        .annotate(write_annotations("Apply Merge Config", false, true, false)),
        Tool::new(
            "verge_pipeline_get",
            "Read the global or per-profile `pipeline.yaml` v1 configuration, returning its revision, enabled state, and a comment-stripped, credential-redacted semantic view (never leaks credentials or `# comments` inside `raw-yaml`).",
            schema_for_type::<PipelineGetArgs>(),
        )
        .with_output_schema::<McpPipelineGetOutput>()
        .annotate(read_annotations("Get Pipeline Config", false)),
        Tool::new(
            "verge_pipeline_upsert_step",
            "Insert or update a single structured `pipeline.yaml` v1 step by `id` (all 9 ops including `js` with inline `code` or existing scoped `file`) with optional `expected_revision` CAS guard. Enforces the 12-key `AGENT_ALLOWED_PIPELINE_KEYS` allowlist (excluding `global-client-fingerprint`), protects `verge-pinned-routes` op/uniqueness and protected network/control-plane keys, validates `js` steps in the Boa 0.22 sandbox within existing scripts-root path scoping (`profiles/` for global, `profiles/<id>/` for profile; no arbitrary file writes), restores unchanged `[REDACTED JS: ...]` placeholders on toggle/rename, validates with `mihomo -t`, reloads core if active, and records an UndoRing v2 snapshot.",
            schema_for_type::<PipelineUpsertStepArgs>(),
        )
        .with_output_schema::<McpPipelineMutationOutput>()
        .annotate(write_annotations("Upsert Pipeline Step", false, true, false)),
        Tool::new(
            "verge_pipeline_remove_step",
            "Remove a `pipeline.yaml` v1 step by `step_id` (including `js` steps) with optional `expected_revision` CAS guard. Blocks removing restricted `raw-yaml` or restricted inline `proxy-node` steps, validates with `mihomo -t`, reloads core if active, and records an UndoRing v2 snapshot.",
            schema_for_type::<PipelineRemoveStepArgs>(),
        )
        .with_output_schema::<McpPipelineMutationOutput>()
        .annotate(write_annotations("Remove Pipeline Step", false, true, false)),
        Tool::new(
            "verge_pipeline_reorder",
            "Reorder all steps in the global or per-profile `pipeline.yaml` v1 (including `js` steps) by exact step ID permutation with optional `expected_revision` CAS guard. Validates with `mihomo -t`, reloads core if active, and records an UndoRing v2 snapshot.",
            schema_for_type::<PipelineReorderArgs>(),
        )
        .with_output_schema::<McpPipelineMutationOutput>()
        .annotate(write_annotations("Reorder Pipeline Steps", false, true, false)),
        Tool::new(
            "verge_pipeline_preview",
            "Zero-write ephemeral preview of a candidate `pipeline.yaml` v1 (`pipeline_yaml` or `steps`): returns a comment-stripped redacted semantic view, redacted effective diff, pipeline warnings, and offline `mihomo -t` validation without modifying disk.",
            schema_for_type::<PipelinePreviewArgs>(),
        )
        .with_output_schema::<McpPipelinePreviewOutput>()
        .annotate(read_annotations("Preview Pipeline Config", false)),
        Tool::new(
            "verge_nodes_list",
            "List nodes across Verge's unified 3-origin Node Pool (`manual`, `subscription`, and live read-only `provider` nodes from Mihomo `/providers/proxies`), with credential redaction, `hidden` state, 8-char pool `node_id` / `node_ref` (`manual:<id>`, `sub:<profile_id>:<id>`), `content_fp` (never fabricated for provider nodes), permanent cached node metrics (`dialers`, `revision`, `ipv4`, `ipv6`, `delay_ms`, `probed_at`, `revision_stale`), and pipeline references.",
            schema_for_type::<NodesListArgs>(),
        )
        .with_output_schema::<McpNodesListOutput>()
        .annotate(read_annotations("List Node Pool", false)),
        Tool::new(
            "verge_node_upsert",
            "Create manual node(s) or update a single manual node in `profiles/nodes.json` via `uri` (`socks5://`, `vless://`, `ss://`), native Mihomo `yaml` (single mapping, bare list, or `proxies:` list), or structured `proxy` mapping. Multi-entry YAML validates upfront and imports atomically (single disk write, single revision bump, single UndoRing v2 snapshot; duplicate content keeps distinct nodes; `node_id` and non-empty `display_name` are rejected for multi-entry YAML). Updating an existing `node_id` (single node only) preserves its stable ID across password/session rotations, supports destination-bound `[REDACTED]` credential restoration, takes effect at the next normal compilation or explicit application, and records an UndoRing v2 snapshot.",
            schema_for_type::<NodeUpsertArgs>(),
        )
        .with_output_schema::<McpNodeUpsertOutput>()
        .annotate(write_annotations("Upsert Manual Node", false, true, false)),
        Tool::new(
            "verge_node_set_hidden",
            "Toggle the `hidden` visibility flag on any node pool entry: a manual node (`node_id`) or a read-only subscription/provider node (`node_ref`: `sub:<profile_id>:<node_id>` or `provider:<profile_id>:<provider>:<name>`). Records an UndoRing v2 snapshot.",
            schema_for_type::<NodeSetHiddenArgs>(),
        )
        .with_output_schema::<McpNodeSetHiddenOutput>()
        .annotate(write_annotations("Set Node Hidden State", false, true, false)),
        Tool::new(
            "verge_node_delete",
            "Delete a manual node from `profiles/nodes.json` with a full pipeline delete reference guard across global and all per-profile pipelines (both enabled AND disabled). If referenced, blocks deletion with the full reference list and recommends `verge_node_set_hidden`. For unreferenced nodes, call without `confirmed: true` first for a confirmation preview; records an UndoRing v2 snapshot when deleted.",
            schema_for_type::<NodeDeleteArgs>(),
        )
        .with_output_schema::<McpNodeDeleteOutput>()
        .annotate(write_annotations("Delete Manual Node", true, false, false)),
        Tool::new(
            "verge_node_probe_ip",
            "On-demand isolated exit IPv4/IPv6, ASN, and IP-type probe for `manual` and `subscription` nodes (up to 24 targets per call, <= 8 targets per ephemeral `verge-mihomo` process, <= 3 concurrent nodes, at most three HTTP requests per node, zero TUN/OS-proxy/controller side effects). Supports optional ordered `dialers` pool node IDs to explicitly override the target's dialer chain (`[]` for direct); omit `dialers` to respect existing composed or native chains. Rejects read-only `provider:...` refs. Persists node metrics permanently (updated by strictly newer probes, max 1,000 entries) in `profiles/node-metrics.json` keyed by `(node_id, dialers)` with a rename-invariant `revision`.",
            schema_for_type::<NodeProbeIpArgs>(),
        )
        .with_output_schema::<McpNodeProbeIpOutput>()
        .annotate(write_annotations("Probe Node Exit IP", false, true, true)),
        Tool::new(
            "verge_compose_profile",
            "Generate a composed profile from a version 1 recipe in composed.yaml. Select explicit Node Pool IDs via verge-nodes. Each alias identifies a route, dialer references another alias. Define verge-groups with named members, verge-routing with ordered rules and a fallback, and optional verge-merge for extra top-level Clash/Mihomo keys (rejects reserved composer keys proxies/proxy-groups/rules/rule-providers and YAML merge keys `<<`; enforces the `AGENT_ALLOWED_PIPELINE_KEYS` allowlist — `mode`, `log-level`, `tcp-concurrent`, `unified-delay`, `find-process-mode`, `keep-alive-interval`, `keep-alive-idle`, `proxy-providers` — blocking `tunnels`, `dns`, `tun`, `listeners`, `external-controller`, `secret`, ports, etc., and protects existing desktop-configured protected keys on overwrite). Pass `dry_run: true` to preview without saving; otherwise creates or overwrites the full profile + recipe (`profiles/<id>/source.yaml`, rotating `previous.yaml`) and reloads Mihomo when active. Because it writes a complete profile and recipe, it is not reverted by `verge_revert_last_change`.",
            schema_for_type::<ComposeProfileArgs>(),
        )
        .with_output_schema::<McpComposeProfileOutput>()
        .annotate(write_annotations("Compose Profile", false, false, false)),
        Tool::new(
            "verge_get_profile_detail",
            "Read any Verge profile (active or inactive): metadata, source kind (local/remote/composed), auto-update policy, redacted YAML (optionally filtered by top-level section), and its JS transform script and enabled state. Never exposes credentials or subscription URLs.",
            schema_for_type::<ProfileDetailArgs>(),
        )
        .with_output_schema::<McpProfileDetailOutput>()
        .annotate(read_annotations("Get Profile Detail", false)),
        Tool::new(
            "verge_get_global_layers",
            "Read the global MergeConfig YAML (redacted), global JS script content and enabled state, persisted redacted `dns_yaml` (even when DNS override is disabled), non-secret network settings summary, and bounded undo history count.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpGlobalLayersOutput>()
        .annotate(read_annotations("Get Global Layers", false)),
        Tool::new(
            "verge_preview_profile_merged",
            "Run the full effective configuration pipeline (source YAML -> global merge -> global script -> profile script -> network overrides) for any profile (active or inactive), validate with `mihomo -t`, and return the redacted merged YAML and counts.",
            schema_for_type::<ProfileDetailArgs>(),
        )
        .with_output_schema::<McpMergedProfilePreviewOutput>()
        .annotate(read_annotations("Preview Merged Profile", false)),
        Tool::new(
            "verge_preview_script",
            "Silently test a candidate profile or global JS script in Verge's Boa sandbox and validate the merged result with `mihomo -t`, returning console logs, warnings, and a redacted structured diff (added/removed/modified proxies, groups, rules) without modifying disk.",
            schema_for_type::<PreviewScriptArgs>(),
        )
        .with_output_schema::<McpPreviewScriptOutput>()
        .annotate(read_annotations("Preview JS Script", false)),
        Tool::new(
            "verge_create_local_profile",
            "Validate a Clash/Mihomo YAML with `mihomo -t` and create a new local Verge profile (optionally activating it). Rejects unresolved `[REDACTED]` placeholders and dangerous inbound/control keys. Records a bounded undo snapshot.",
            schema_for_type::<CreateLocalProfileArgs>(),
        )
        .with_output_schema::<McpCreateLocalProfileOutput>()
        .annotate(write_annotations("Create Local Profile", false, false, false)),
        Tool::new(
            "verge_update_profile_yaml",
            "Update the YAML of any profile (active or inactive) after `mihomo -t` validation. Automatically restores real credentials for unchanged existing nodes/providers/keys that keep `[REDACTED]` placeholders, and rejects any remaining unresolved placeholders. For remote subscription profiles, defaults to soft guidance recommending `verge_set_profile_script` unless `allow_remote_overwrite: true` is passed after user confirmation.",
            schema_for_type::<UpdateProfileYamlArgs>(),
        )
        .with_output_schema::<McpUpdateProfileYamlOutput>()
        .annotate(write_annotations("Update Profile YAML", false, true, false)),
        Tool::new(
            "verge_set_profile_script",
            "Set, update, enable, or disable the JS transform script for any profile (active or inactive). Validates via Boa sandbox and `mihomo -t`, reloads core if active, and records a bounded undo snapshot.",
            schema_for_type::<SetProfileScriptArgs>(),
        )
        .with_output_schema::<McpSetScriptOutput>()
        .annotate(write_annotations("Set Profile Script", false, true, false)),
        Tool::new(
            "verge_set_global_script",
            "Set, update, enable, or disable Verge's global JS transform script. Validates affected profiles via Boa sandbox and `mihomo -t`, reloads core, and records a bounded undo snapshot.",
            schema_for_type::<SetGlobalScriptArgs>(),
        )
        .with_output_schema::<McpSetScriptOutput>()
        .annotate(write_annotations("Set Global Script", false, true, false)),
        Tool::new(
            "verge_update_profile_meta",
            "Update a profile's display name or automatic subscription update policy (interval updates are allowed for remote profiles only). Records a bounded undo snapshot.",
            schema_for_type::<UpdateProfileMetaArgs>(),
        )
        .with_output_schema::<McpUpdateProfileMetaOutput>()
        .annotate(write_annotations("Update Profile Metadata", false, true, false)),
        Tool::new(
            "verge_delete_profile",
            "Permanently delete a non-active Verge profile (cannot be undone via `verge_revert_last_change`). Call without `confirmed: true` first to receive a destructive impact preview for user confirmation.",
            schema_for_type::<DeleteProfileArgs>(),
        )
        .with_output_schema::<McpDeleteProfileOutput>()
        .annotate(write_annotations("Delete Profile", true, false, false)),
        Tool::new(
            "verge_update_network_settings",
            "Update Verge network settings (mixed_port, allow_lan, ipv6, unified_delay, log_level, system_proxy_enabled, tun_enabled, dns_override_enabled, dns_yaml; never exposes helper install/uninstall or app quit). High-impact connectivity changes require `confirmed: true` after showing the returned impact preview to the user; low-risk changes apply directly.",
            schema_for_type::<UpdateNetworkSettingsArgs>(),
        )
        .with_output_schema::<McpUpdateNetworkSettingsOutput>()
        .annotate(write_annotations("Update Network Settings", true, true, false)),
        Tool::new(
            "verge_revert_last_change",
            "Revert the most recent (or specified `snapshot_id`) AI-triggered config, script, merge, network, system proxy, automation, Tailscale, or app settings change from Verge's bounded 5-snapshot ring buffer.",
            schema_for_type::<RevertLastChangeArgs>(),
        )
        .with_output_schema::<McpRevertChangeOutput>()
        .annotate(write_annotations("Revert Last AI Change", false, false, false)),
        Tool::new(
            "verge_get_system_proxy",
            "Read full SystemProxySettings (`host`, `bypass`, `effective_bypass`, `use_default_bypass`, `validate_bypass`, `pac_mode`, `pac_script`, `guard_enabled`, `guard_interval_secs`) and live per-interface SystemProxyState (`enabled`, `recovery_pending`, `services[]` with HTTP/HTTPS/SOCKS/AutoProxy PAC URL, bypass, and partial_enabled).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpSystemProxyOutput>()
        .annotate(read_annotations("Get System Proxy", false)),
        Tool::new(
            "verge_update_system_proxy",
            "Update Verge system proxy settings or toggle OS system proxy. Prefer `add_bypass`/`remove_bypass` for incremental bypass edits (applies directly without clearing existing entries). High-impact changes (`enabled`, `host`, `pac_mode`, `pac_script`, `use_default_bypass: false`, introducing wildcard-all bypass entries such as `*` or `*.*`, or clearing all bypasses via `bypass: []` or `remove_bypass`) require `confirmed: true` after showing the returned impact preview. Records a bounded undo snapshot.",
            schema_for_type::<UpdateSystemProxyArgs>(),
        )
        .with_output_schema::<McpUpdateSystemProxyOutput>()
        .annotate(write_annotations("Update System Proxy", true, true, false)),
        Tool::new(
            "verge_get_automation",
            "Read Network Doctor automation settings (`observe_enabled`, `active_probes_enabled`), smart `failover_policy`, `recent_failover_events`, configured `network_scenes[]`, and live `network_scene_status` (primary service/interface, Wi-Fi SSID, matched scene, last error).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpAutomationOutput>()
        .annotate(read_annotations("Get Automation Settings", false)),
        Tool::new(
            "verge_update_automation",
            "Update Network Doctor switches (`observe_enabled`, `active_probes_enabled`), smart `failover_policy`, and `network_scenes` (full replace or safe incremental `upsert_scene` / `delete_scene_id`, max 32 scenes). Adding or modifying a network scene whose action sets `system_proxy` requires `confirmed: true` after showing the returned impact preview. Validates via domain rules, saves atomically, and records a bounded undo snapshot.",
            schema_for_type::<UpdateAutomationArgs>(),
        )
        .with_output_schema::<McpUpdateAutomationOutput>()
        .annotate(write_annotations("Update Automation Settings", false, true, false)),
        Tool::new(
            "verge_revert_failover",
            "Revert an automatic smart failover event by `event_id`, switching the affected proxy group back to its original node.",
            schema_for_type::<RevertFailoverArgs>(),
        )
        .with_output_schema::<McpRevertFailoverOutput>()
        .annotate(write_annotations("Revert Failover Event", false, false, false)),
        Tool::new(
            "verge_update_tailscale_settings",
            "Update Verge's Tailscale settings (`enabled`, `hostname`, `route_ips`, `magic_dns`, `subnets`, `exit_node` / `clear_exit_node`). Toggling `enabled` or changing `exit_node` requires `confirmed: true` after showing the returned impact preview (first-time sign-in still requires browser auth in Verge Settings). Records a bounded undo snapshot.",
            schema_for_type::<UpdateTailscaleSettingsArgs>(),
        )
        .with_output_schema::<McpUpdateTailscaleSettingsOutput>()
        .annotate(write_annotations("Update Tailscale Settings", true, true, false)),
        Tool::new(
            "verge_get_app_settings",
            "Read non-sensitive Verge application preferences (`theme`, `language`, `log_limit`, read-only `launch_at_login`, `global_hotkey`, `tailremote_targets`), `app_version`, `data_directory`, `helper_status`, and redacted `external_controller` summary (never exposes `secret`).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpAppSettingsOutput>()
        .annotate(read_annotations("Get App Settings", false)),
        Tool::new(
            "verge_update_app_settings",
            "Update safe Verge UI/app preferences (`theme`, `language`, `log_limit`, `global_hotkey`/`clear_global_hotkey`, `tailremote_targets`). Strictly forbids modifying `launch_at_login`, `mcp`, `external_controller`, or resetting settings scopes. Records a bounded undo snapshot.",
            schema_for_type::<UpdateAppSettingsArgs>(),
        )
        .with_output_schema::<McpUpdateAppSettingsOutput>()
        .annotate(write_annotations("Update App Settings", false, true, false)),
        Tool::new(
            "verge_check_app_update",
            "Read-only check comparing the current Verge version against the latest GitHub Release (never downloads or installs updates).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpAppUpdateStatusOutput>()
        .annotate(read_annotations("Check App Update", true)),
        Tool::new(
            "verge_update_geodata",
            "Download and apply official GeoIP, GeoSite, or Country GeoData and reload Mihomo core (`kind`: \"geoip\" | \"geosite\" | \"country\"). Requires `confirmed: true` after informing the user that reloading the core may briefly interrupt active connections.",
            schema_for_type::<UpdateGeoDataArgs>(),
        )
        .with_output_schema::<McpUpdateGeoDataOutput>()
        .annotate(write_annotations("Update GeoData", true, true, true)),
        Tool::new(
            "tap_status",
            "Read-only MitM capture status (`running`, `paused`, `proxy_addr`, `ca_trusted`, `core_version`, `diagnostics_capability`: `unknown` | `supported` | `legacy`, `compatibility_hint`, `capture_count`, `commit_seq`, `scope_mode`). `diagnostics_capability` reflects `verge-tapd`'s actual `/api/status` `diagnostics` flag rather than guessing from version strings. Returns `running: false` when stopped and never auto-starts verge-tapd.",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpTapStatusOutput>()
        .annotate(read_annotations("MitM Capture Status", false)),
        Tool::new(
            "tap_list_flows",
            "List sanitized MitM captured flow metadata (no raw headers, query parameters, or request/response bodies). Fails with conflict when MitM capture is not running.",
            schema_for_type::<TapListFlowsArgs>(),
        )
        .with_output_schema::<McpTapFlowsOutput>()
        .annotate(read_annotations("MitM List Flows", false)),
        Tool::new(
            "tap_wait_events",
            "Wait up to 15 seconds for redacted flow updates. Supply after_seq to resume, flow_id and until (any, first_body_byte, first_sse_event, completed) to follow one flow.",
            schema_for_type::<super::backend::TapWaitArgs>(),
        )
        .with_output_schema::<super::backend::TapWaitOutput>()
        .annotate(read_annotations("MitM Wait for Events", false)),
        Tool::new(
            "tap_get_flow",
            "Get sanitized metadata and safe public media type for a single MitM captured flow by ID (no raw cookies, headers, query parameters, or bodies).",
            schema_for_type::<TapGetFlowArgs>(),
        )
        .with_output_schema::<McpTapFlowSummary>()
        .annotate(read_annotations("MitM Get Flow", false)),
        Tool::new(
            "tap_search_flows",
            "Search sanitized MitM captured flow metadata by host substring (no raw headers, query parameters, or bodies).",
            schema_for_type::<TapSearchFlowsArgs>(),
        )
        .with_output_schema::<McpTapFlowsOutput>()
        .annotate(read_annotations("MitM Search Flows", false)),
        Tool::new(
            "tap_get_config",
            "Read-only full MitM capture configuration and runtime routing status (`running`, `paused`, `binary_available`, `proxy_addr`, `return_port`, `ca_trusted`, `scope_mode`, `upstream_mode`, `domains`, `processes`, `bypass_hosts`, `block_quic`, `storage_mb`, `loop_guard`, `run_mode`).",
            schema_for_type::<EmptyArgs>(),
        )
        .with_output_schema::<McpTapConfigOutput>()
        .annotate(read_annotations("MitM Get Config", false)),
        Tool::new(
            "tap_update_scope",
            "Incrementally update MitM capture scope and upstream settings (`add_domains`/`remove_domains`, `add_processes`/`remove_processes`, `add_bypass_hosts`/`remove_bypass_hosts`, `scope_mode`, `upstream_mode`, `block_quic`, `storage_mb`). Hot-reloads Mihomo when capture is running, reports overridden live Mihomo rules, and records an undo snapshot for `verge_revert_last_change`. Switching `scope_mode` to `\"all_http\"` requires `confirmed: true`.",
            schema_for_type::<TapUpdateScopeArgs>(),
        )
        .with_output_schema::<McpTapUpdateScopeOutput>()
        .annotate(write_annotations("MitM Update Scope", false, true, false)),
        Tool::new(
            "tap_control",
            "For an isolated temporary capture, start with explicit domains and/or processes and ttl_secs (1..900). Use the returned instance_id for reads and controls. Renew with a new window from now (up to 900s, one hour total). Control MitM capture session (`action`: \"start\" | \"renew\" | \"stop\" | \"pause\" | \"resume\" | \"clear_flows\"). `\"start\"` and `\"stop\"` reload Mihomo and require `confirmed: true`; `\"pause\"`, `\"resume\"`, and `\"clear_flows\"` execute directly.",
            schema_for_type::<TapControlArgs>(),
        )
        .with_output_schema::<McpTapControlOutput>()
        .annotate(write_annotations("MitM Control", true, false, false)),
        Tool::new(
            "tap_inspect_flow",
            "Read one flow. Defaults to metadata. Select only needed sections with include_*; use sanitized offsets returned by each section for subsequent pages. No additional confirmation for reads.",
            schema_for_type::<super::backend::TapInspectFlowArgs>(),
        )
        .with_output_schema::<McpTapInspectFlowOutput>()
        .annotate(read_annotations("MitM Inspect Flow", false)),
        Tool::new(
            "tap_get_rules",
            "Read rule group and breakpoint metadata. Optionally list operations or variable names. Arguments and values stay masked. Never write this preview back as rules.",
            schema_for_type::<TapGetRulesArgs>(),
        )
        .with_output_schema::<McpTapRulesetOutput>()
        .annotate(read_annotations("MitM Get Rules", false)),
        Tool::new(
            "tap_update_rules",
            "Replace Whistle rule groups, values, and breakpoint rules (hot-reloaded when `verge-tapd` is running, or persisted to disk for the next capture start when stopped). Records an undo snapshot so `verge_revert_last_change` can restore the previous ruleset.",
            schema_for_type::<TapUpdateRulesArgs>(),
        )
        .with_output_schema::<McpTapUpdateRulesOutput>()
        .annotate(write_annotations("MitM Update Rules", false, true, false)),
        Tool::new(
            "tap_compose",
            "Send a custom HTTP/HTTPS request through the running MitM capture proxy and return the captured `flow_id`. Requires `confirmed: true`.",
            schema_for_type::<TapComposeArgs>(),
        )
        .with_output_schema::<McpTapComposeOutput>()
        .annotate(write_annotations("MitM Compose Request", true, false, true)),
    ]
}

fn build_resources() -> Vec<Resource> {
    vec![
        Resource::new(RESOURCE_STATUS_URI, "status")
            .with_title("Verge Network Overview")
            .with_description("Current Verge runtime status, active profile summary, run mode, and proxy/TUN overview.")
            .with_mime_type("application/json"),
        Resource::new(RESOURCE_PROXIES_URI, "proxies")
            .with_title("Verge Proxy Groups")
            .with_description("Current Mihomo proxy groups, selected nodes, and latest recorded latencies.")
            .with_mime_type("application/json"),
        Resource::new(RESOURCE_DIAGNOSTICS_URI, "diagnostics_latest")
            .with_title("Latest Network Diagnostics")
            .with_description("Latest Network Doctor health report, findings, failover history, and static config audit.")
            .with_mime_type("application/json"),
        Resource::new(RESOURCE_RULES_SUMMARY_URI, "rules_summary")
            .with_title("Routing Rules Summary")
            .with_description("Aggregated counts of active routing rules by type and target plus top pinned rules.")
            .with_mime_type("application/json"),
    ]
}

fn build_prompts() -> Vec<Prompt> {
    vec![
        Prompt::new(
            PROMPT_DIAGNOSE_WEBSITE,
            Some("Structured troubleshooting guide for diagnosing why a website or endpoint cannot be reached through Verge."),
            Some(vec![
                PromptArgument::new("target")
                    .with_title("Target domain or URL")
                    .with_description("Domain name, URL, or IP address that fails to load.")
                    .with_required(true),
            ]),
        )
        .with_title("Diagnose Website"),
        Prompt::new(
            PROMPT_PICK_BEST_NODE,
            Some("Guided workflow for finding and optionally switching to the fastest, most reliable proxy node."),
            Some(vec![
                PromptArgument::new("group")
                    .with_title("Proxy group")
                    .with_description("Optional selector proxy group name to inspect and benchmark.")
                    .with_required(false),
            ]),
        )
        .with_title("Pick Best Node"),
        Prompt::new(
            PROMPT_ROUTE_DOMAIN,
            Some("Safe preview -> confirm -> apply workflow for routing a domain as direct, proxy, or reject."),
            Some(vec![
                PromptArgument::new("domain")
                    .with_title("Domain")
                    .with_description("Domain name to route (e.g. github.com).")
                    .with_required(true),
                PromptArgument::new("action")
                    .with_title("Routing action")
                    .with_description("Desired action: direct, proxy, or reject.")
                    .with_required(true),
            ]),
        )
        .with_title("Route Domain"),
        Prompt::new(
            PROMPT_EDIT_PROFILE_SCRIPT,
            Some("Inspect a profile, author a Boa-safe JS `main(config)` transform, preview its diff and `mihomo -t` result, then apply and summarize."),
            Some(vec![
                PromptArgument::new("profile")
                    .with_title("Profile ID or name")
                    .with_description("Optional profile ID or display name (defaults to active profile).")
                    .with_required(false),
                PromptArgument::new("goal")
                    .with_title("Transformation goal")
                    .with_description("Desired script behavior (e.g. prepend custom rules, filter nodes, adjust groups).")
                    .with_required(true),
            ]),
        )
        .with_title("Edit Profile Script"),
        Prompt::new(
            PROMPT_ADD_CUSTOM_NODES,
            Some("Automatically choose YAML editing for local profiles or JS transform scripting for remote subscriptions when adding custom proxy nodes."),
            Some(vec![
                PromptArgument::new("profile")
                    .with_title("Profile ID or name")
                    .with_description("Optional profile ID or display name (defaults to active profile).")
                    .with_required(false),
                PromptArgument::new("nodes_description")
                    .with_title("Nodes description")
                    .with_description("Custom proxy node details, target proxy groups, and optional routing rules.")
                    .with_required(true),
            ]),
        )
        .with_title("Add Custom Nodes"),
        Prompt::new(
            PROMPT_CONFIGURE_NETWORK_SAFELY,
            Some("Inspect current Verge network settings, identify disconnect risks, confirm high-impact changes with the user, and apply safely with rollback support."),
            Some(vec![
                PromptArgument::new("goal")
                    .with_title("Network settings goal")
                    .with_description("Desired network change (e.g. change mixed_port, toggle TUN/system proxy, adjust DNS or log_level).")
                    .with_required(true),
            ]),
        )
        .with_title("Configure Network Safely"),
    ]
}

impl ServerHandler for VergeMcpHandler {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_prompts()
            .build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("verge", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Verge local proxy diagnostics and configuration MCP server. Follow these operating rules:\n\
1. Always inspect first (`verge_status`, `verge_profiles`, `verge_get_profile_detail`, `verge_get_global_layers`, `verge_get_system_proxy`, `verge_get_automation`, `verge_get_app_settings`) to check redacted configuration and runtime state. When troubleshooting unavailable TUN mode, check `verge_status.helper_status` first. Before editing DNS overrides, read the existing persisted `dns_yaml` via `verge_get_global_layers`.\n\
2. Choose the right editing layer: edit `local` profiles directly via `verge_update_profile_yaml` (keep `[REDACTED]` / `[REDACTED_URL]` on existing nodes/providers/keys so Verge auto-preserves their real credentials on disk, and supply real credentials only for newly added or renamed nodes/providers); for `remote` subscriptions prefer `verge_set_profile_script` so subscription refreshes never overwrite user changes; for independent residential/landing nodes use the Node Pool (`verge_nodes_list`, `verge_node_upsert`, `verge_node_set_hidden`, `verge_node_delete`, `verge_node_probe_ip`); for reproducible recipe-based profiles use `verge_compose_profile` (preview with `dry_run: true` first; deep-copies selected nodes, supports optional `verge-merge` top-level overrides while rejecting reserved composer keys and MCP-protected network/control-plane keys such as `dns:`/`tun:`/`listeners:`/`external-controller`); for structured 9-op transforms (`proxy-node`, `chain-provider`, `upsert-group`, `filter-group`, `prepend-rules`, `append-rules`, `remove-rules`, `raw-yaml`, `js` with `code` or existing scoped `file`) use `verge_pipeline_get`, `verge_pipeline_preview`, `verge_pipeline_upsert_step`, `verge_pipeline_remove_step`, `verge_pipeline_reorder` (prefer `expected_revision` CAS; keep `[REDACTED JS: ...]` intact on unchanged inline JS when toggling/renaming), `verge_add_rule`, `verge_merge_apply`, or `verge_set_global_script`.\n\
3. Prefer incremental, non-destructive tools when adjusting lists: for system proxy bypass edits, call `verge_get_system_proxy` then `verge_update_system_proxy` with `add_bypass`/`remove_bypass` so existing user entries are never accidentally cleared; for Wi-Fi network scenes and smart failover, use `verge_get_automation` + `verge_update_automation` (`upsert_scene` / `delete_scene_id`) and `verge_revert_failover`.\n\
4. Always validate JS transforms with `verge_preview_script` (Boa sandbox + `mihomo -t` + redacted diff) before calling `verge_set_profile_script` or `verge_set_global_script`.\n\
5. For destructive or connectivity-affecting changes (`verge_delete_profile`, high-impact `verge_update_network_settings`, high-impact `verge_update_system_proxy`, high-impact `verge_update_tailscale_settings`, `verge_update_geodata`, or remote YAML overwrite), call first without `confirmed: true` / `allow_remote_overwrite: true` to inspect the structured impact preview (`needs_confirmation: true`), explain the exact changes and potential disconnect or irreversibility risk to the user in chat, and only re-call with `confirmed: true` / `allow_remote_overwrite: true` after explicit user approval.\n\
6. After any write succeeds, summarize concisely what changed, whether Mihomo reloaded, and remind the user they can undo recent changes via `verge_revert_last_change` (bounded 5-snapshot history; profile deletion and GeoData updates are not undone via `verge_revert_last_change`).",
            )
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListToolsResult, McpError>> + Send + '_ {
        let tools = (*self.tools).clone();
        std::future::ready(Ok(ListToolsResult::with_all_items(tools)))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|tool| tool.name == name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.to_string();
        if !self.tools.iter().any(|tool| tool.name.as_ref() == name) {
            return Err(McpError::invalid_params(
                format!("unknown tool: {name}"),
                None,
            ));
        }
        let auth = self.auth_from_context(&context);
        let args = request.arguments.unwrap_or_default();
        let dry_run_add_rule = name == "verge_add_rule"
            && args
                .get("dry_run")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let write_action = is_write_tool(&name) && !dry_run_add_rule;
        if write_action && let Err(err) = self.state.revalidate_write(&auth) {
            self.state.record_audit(
                &auth,
                McpCallKind::Tool,
                &name,
                true,
                false,
                err.message.clone(),
            );
            return Ok(tool_error_result(&err).into());
        }

        let execution = tokio::select! {
            result = self.execute_tool(&name, args, &auth) => result,
            _ = context.ct.cancelled(), if name == "tap_wait_events" => {
                Err(AppError::new(ErrorCode::Conflict, "MitM wait cancelled"))
            }
        };
        match execution {
            Ok((payload, summary)) => {
                let awaiting_confirmation = payload
                    .get("needs_confirmation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.state.record_audit(
                    &auth,
                    McpCallKind::Tool,
                    &name,
                    write_action && !awaiting_confirmation,
                    true,
                    summary,
                );
                Ok(tool_ok_result(payload).into())
            }
            Err(error) => {
                self.state.record_audit(
                    &auth,
                    McpCallKind::Tool,
                    &name,
                    write_action,
                    false,
                    safe_audit_error_summary(&name, write_action, &error),
                );
                Ok(tool_error_result(&error).into())
            }
        }
    }

    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListResourcesResult, McpError>> + Send + '_ {
        std::future::ready(Ok(ListResourcesResult::with_all_items(build_resources())))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        let auth = self.auth_from_context(&context);
        let result: Result<Value, AppError> = match uri.as_str() {
            RESOURCE_STATUS_URI => self.backend.status().await.and_then(to_json_value),
            RESOURCE_PROXIES_URI => self.backend.proxies().await.and_then(to_json_value),
            RESOURCE_DIAGNOSTICS_URI => self.backend.doctor().await.and_then(to_json_value),
            RESOURCE_RULES_SUMMARY_URI => {
                self.backend.rules_summary().await.and_then(to_json_value)
            }
            other => {
                return Err(McpError::resource_not_found(
                    format!("unknown resource URI: {other}"),
                    None,
                ));
            }
        };
        match result {
            Ok(value) => {
                self.state.record_audit(
                    &auth,
                    McpCallKind::Resource,
                    &uri,
                    false,
                    true,
                    "Resource read",
                );
                let text =
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                let content = ResourceContents::TextResourceContents {
                    uri,
                    mime_type: Some("application/json".into()),
                    text,
                    meta: None,
                };
                Ok(ReadResourceResult::new(vec![content]).into())
            }
            Err(error) => {
                self.state.record_audit(
                    &auth,
                    McpCallKind::Resource,
                    &uri,
                    false,
                    false,
                    error.message.clone(),
                );
                Err(McpError::internal_error(error.message, None))
            }
        }
    }

    fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListPromptsResult, McpError>> + Send + '_ {
        std::future::ready(Ok(ListPromptsResult::with_all_items(build_prompts())))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        let auth = self.auth_from_context(&context);
        let args = request.arguments.unwrap_or_default();
        let built = match request.name.as_str() {
            PROMPT_DIAGNOSE_WEBSITE => {
                let target = args
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'diagnose_website' requires non-empty 'target'",
                            None,
                        )
                    })?;
                GetPromptResult::new(vec![PromptMessage::new_text(
                    Role::User,
                    format!(
                        "请帮我排查为什么无法正常访问 `{target}`：\n\
1. 先调用 `verge_status` 和 `verge_doctor` 检查内核、模式与近期诊断报告；\n\
2. 调用 `verge_explain_rule`（target=`{target}`）确认命中的分流规则与出口策略；\n\
3. 调用 `verge_connections`（host=`{target}`）与 `verge_logs`（level=`warning`）查看失败链路与错误日志；\n\
4. 若指向某个代理组，检查 `verge_proxies` 并使用 `verge_delay_test` 验证当前节点连通性；\n\
5. 最后给出根因结论和具体建议（如需修改节点或规则，先向我确认后再执行写操作）。"
                    ),
                )])
                .with_description(format!("Troubleshoot reachability for {target}"))
            }
            PROMPT_PICK_BEST_NODE => {
                let group_hint = args
                    .get("group")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let text = match group_hint {
                    Some(group) => format!(
                        "请帮我在代理组 `{group}` 中找出当前最稳最快的节点：\n\
1. 调用 `verge_proxies` 查看 `{group}` 当前选中节点与成员列表；\n\
2. 调用 `verge_test_group_delay`（group=`{group}`）批量测速并按延迟排序；\n\
3. 汇总前 3 个最快可用节点及延迟对比；\n\
4. 如果当前具备写权限且确认需要切换，可调用 `verge_select_fastest_proxy` 或 `verge_select_proxy` 切换。"
                    ),
                    None => "请帮我找出当前最稳最快的代理节点：\n\
1. 先调用 `verge_proxies` 识别主要手动选择代理组（Selector）；\n\
2. 对主代理组调用 `verge_test_group_delay` 批量测速并按延迟排序；\n\
3. 列出最快可用节点与当前节点对比，并在我确认后协助切换。"
                        .to_owned(),
                };
                GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
                    .with_description("Find and compare the fastest reachable proxy nodes")
            }
            PROMPT_ROUTE_DOMAIN => {
                let domain = args
                    .get("domain")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'route_domain' requires non-empty 'domain'",
                            None,
                        )
                    })?;
                let action = args
                    .get("action")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| matches!(s.as_str(), "direct" | "proxy" | "reject"))
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'route_domain' requires 'action' in ['direct', 'proxy', 'reject']",
                            None,
                        )
                    })?;
                let target_hint = match action.as_str() {
                    "direct" => "DIRECT",
                    "reject" => "REJECT",
                    _ => "PROXY（或先调用 verge_proxies 确认主代理组名称）",
                };
                GetPromptResult::new(vec![PromptMessage::new_text(
                    Role::User,
                    format!(
                        "请帮我把域名 `{domain}` 配置为 `{action}`（目标策略：{target_hint}），严格遵循「预览 -> 确认 -> 生效」步骤：\n\
1. 先调用 `verge_explain_rule`（target=`{domain}`）查看当前实际命中规则；\n\
2. 调用 `verge_add_rule` 并设置 `dry_run=true` 预览置顶规则 `DOMAIN-SUFFIX,{domain},<TARGET>` 的校验结果；\n\
3. 将预览变更清晰展示给我确认；\n\
4. 经我确认后，再调用 `verge_add_rule`（`dry_run=false`）写入并再次用 `verge_explain_rule` 验证生效。"
                    ),
                )])
                .with_description(format!("Safely route {domain} via {action}"))
            }
            PROMPT_EDIT_PROFILE_SCRIPT => {
                let goal = args
                    .get("goal")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'edit_profile_script' requires non-empty 'goal'",
                            None,
                        )
                    })?;
                let profile_hint = args
                    .get("profile")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let target_desc = profile_hint
                    .map(|value| format!("配置 `{value}`"))
                    .unwrap_or_else(|| "当前生效配置".into());
                GetPromptResult::new(vec![PromptMessage::new_text(
                    Role::User,
                    format!(
                        "请帮我为{target_desc}编写并安全应用 JS 处理脚本，目标：{goal}\n\
1. 先调用 `verge_profiles` 与 `verge_get_profile_detail` 读取脱敏后的配置结构和现有脚本；\n\
2. 编写符合 Boa 沙箱规范的 `function main(config, profileName, context)`（做好数组/字段判空，避免 Promise/undefined/循环引用）；\n\
3. 必须先调用 `verge_preview_script` 试跑脚本并校验 `mihomo -t`，向我汇报新增/修改/删除的节点、代理组与规则 diff 及任何警告；\n\
4. 校验通过后调用 `verge_set_profile_script`（若为跨配置通用逻辑则说明理由并改用 `verge_set_global_script`）；\n\
5. 生效后用简明语言总结改动要点，并告知如需回滚可调用 `verge_revert_last_change`。"
                    ),
                )])
                .with_description(format!("Author and preview a profile script for: {goal}"))
            }
            PROMPT_ADD_CUSTOM_NODES => {
                let nodes_description = args
                    .get("nodes_description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'add_custom_nodes' requires non-empty 'nodes_description'",
                            None,
                        )
                    })?;
                let profile_hint = args
                    .get("profile")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let target_desc = profile_hint
                    .map(|value| format!("配置 `{value}`"))
                    .unwrap_or_else(|| "当前生效配置".into());
                GetPromptResult::new(vec![PromptMessage::new_text(
                    Role::User,
                    format!(
                        "请帮我向{target_desc}添加自定义节点：{nodes_description}\n\
1. 先调用 `verge_profiles` 和 `verge_get_profile_detail` 查看该配置的 `source_kind`（`local` 还是 `remote`）以及现有代理组名称；\n\
2. 自动分流策略：\n\
   - 如果是 `local` 本地配置：直接准备完整的新 YAML 并调用 `verge_update_profile_yaml`（保留原有节点的 `[REDACTED]` 即可自动还原并保留真实凭据，仅对新增节点填写真实凭据）；\n\
   - 如果是 `remote` 远程订阅：优先用 JS 处理脚本将节点追加到 `config.proxies` 并挂入目标代理组（避免下次订阅更新覆盖），先调用 `verge_preview_script` 验证 `mihomo -t` 与 diff，再调用 `verge_set_profile_script`；\n\
3. 如果需要配套分流规则，将规则置顶插入到 `config.rules`；\n\
4. 完成后简洁总结新增节点、加入的代理组、是否重载内核及回滚方法（`verge_revert_last_change`）。"
                    ),
                )])
                .with_description("Add custom proxy nodes using local YAML or remote profile script")
            }
            PROMPT_CONFIGURE_NETWORK_SAFELY => {
                let goal = args
                    .get("goal")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        McpError::invalid_params(
                            "prompt 'configure_network_safely' requires non-empty 'goal'",
                            None,
                        )
                    })?;
                GetPromptResult::new(vec![PromptMessage::new_text(
                    Role::User,
                    format!(
                        "请帮我安全调整 Verge 网络设置，目标：{goal}\n\
1. 先调用 `verge_status` 与 `verge_get_global_layers` 读取当前网络设置（端口、允许局域网、IPv6、系统代理、TUN、DNS 覆写、日志等级）；\n\
2. 调用 `verge_update_network_settings` 时，若改动涉及高风险连通性字段（`mixed_port`、`system_proxy_enabled`、`tun_enabled`、`dns_override_enabled`、`dns_yaml`、`allow_lan`），先不传 `confirmed: true` 获取结构化影响预览；\n\
3. 将具体变更项与潜在断网 / 本 AI 会话短暂中断风险清晰告知我，等我明确确认后再携带 `confirmed: true` 执行；\n\
4. 生效后简洁汇报实际生效的网络状态以及如何使用 `verge_revert_last_change` 立即还原。"
                    ),
                )])
                .with_description(format!("Safely configure Verge network settings for: {goal}"))
            }
            other => {
                return Err(McpError::invalid_params(
                    format!("unknown prompt: {other}"),
                    None,
                ));
            }
        };
        self.state.record_audit(
            &auth,
            McpCallKind::Prompt,
            &request.name,
            false,
            true,
            "Prompt rendered",
        );
        Ok(built.into())
    }
}

impl VergeMcpHandler {
    // Bind reads to the process on both sides of the await. Expiry, a restart
    // or user takeover during a long wait must invalidate its result.
    async fn scoped_tap_read<T>(
        &self,
        auth: &AuthContext,
        expected: Option<String>,
        read: impl FnOnce() -> super::backend::BoxFutureResult<T>,
    ) -> Result<(T, String), AppError> {
        let instance = self
            .backend
            .tap_read_instance(auth.clone(), expected)
            .await?;
        let result = read().await?;
        self.backend
            .tap_read_instance(auth.clone(), Some(instance.clone()))
            .await?;
        Ok((result, instance))
    }

    async fn execute_tool(
        &self,
        name: &str,
        args: Map<String, Value>,
        auth: &AuthContext,
    ) -> Result<(Value, String), AppError> {
        match name {
            "verge_status" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.status().await?;
                Ok((to_json_value(out)?, "Loaded Verge status".into()))
            }
            "verge_proxies" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.proxies().await?;
                let count = out.groups.len();
                Ok((to_json_value(out)?, format!("Listed {count} proxy groups")))
            }
            "verge_connections" => {
                let parsed: ConnectionsArgs = parse_args(args)?;
                let limit = parsed.limit.unwrap_or(DEFAULT_CONNECTIONS_LIMIT);
                let include_closed = parsed.include_closed.unwrap_or(false);
                let out = self
                    .backend
                    .connections(parsed.host, parsed.chain, limit, include_closed)
                    .await?;
                let count = out.connections.len();
                let summary = if include_closed {
                    let closed_count = out.closed_connections.as_ref().map_or(0, Vec::len);
                    format!("Listed {count} active and {closed_count} closed connections")
                } else {
                    format!("Listed {count} connections")
                };
                Ok((to_json_value(out)?, summary))
            }
            "verge_rules" => {
                let parsed: RulesArgs = parse_args(args)?;
                let limit = parsed.limit.unwrap_or(DEFAULT_RULES_LIMIT);
                let out = self.backend.rules(parsed.query, limit).await?;
                let count = out.rules.len();
                Ok((to_json_value(out)?, format!("Listed {count} rules")))
            }
            "verge_logs" => {
                let parsed: LogsArgs = parse_args(args)?;
                let limit = parsed.limit.unwrap_or(DEFAULT_LOGS_LIMIT);
                let out = self
                    .backend
                    .logs(parsed.source, parsed.level, limit)
                    .await?;
                let count = out.count;
                Ok((to_json_value(out)?, format!("Loaded {count} redacted logs")))
            }
            "verge_doctor" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.doctor().await?;
                Ok((to_json_value(out)?, "Loaded Network Doctor state".into()))
            }
            "verge_tailscale_status" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.tailscale_status().await?;
                let state = out.state.clone();
                Ok((to_json_value(out)?, format!("Tailscale state: {state}")))
            }
            "verge_profiles" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.profiles().await?;
                let count = out.profiles.len();
                Ok((to_json_value(out)?, format!("Listed {count} profiles")))
            }
            "verge_delay_test" => {
                let parsed: DelayTestArgs = parse_args(args)?;
                let out = self
                    .backend
                    .delay_test(parsed.proxy, parsed.url, parsed.timeout_ms)
                    .await?;
                let summary = format!("{} delay: {}ms", out.proxy, out.delay_ms);
                Ok((to_json_value(out)?, summary))
            }
            "verge_test_group_delay" => {
                let parsed: GroupDelayArgs = parse_args(args)?;
                let out = self
                    .backend
                    .test_group_delay(parsed.group, parsed.url, parsed.timeout_ms)
                    .await?;
                let summary = format!(
                    "Tested group {} ({}/{} reachable)",
                    out.group, out.reachable_count, out.tested_count
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_explain_rule" => {
                let parsed: ExplainRuleArgs = parse_args(args)?;
                let out = self.backend.explain_rule(parsed.target).await?;
                let summary = format!("Explained rule for {}", out.normalized_host);
                Ok((to_json_value(out)?, summary))
            }
            "verge_merge_preview" => {
                let parsed: MergeYamlArgs = parse_args(args)?;
                let out = self.backend.merge_preview(parsed.yaml).await?;
                let summary = format!("Previewed {} changed keys", out.changed_keys.len());
                Ok((to_json_value(out)?, summary))
            }
            "verge_run_diagnostics" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.run_diagnostics().await?;
                let summary = format!("Diagnostics completed ({} findings)", out.findings.len());
                Ok((to_json_value(out)?, summary))
            }
            "verge_set_mode" => {
                let parsed: SetModeArgs = parse_args(args)?;
                let mode = parse_run_mode(&parsed.mode)?;
                let out = self.backend.set_mode(auth.clone(), mode).await?;
                let summary = format!("Mode switched to {}", out.mode);
                Ok((to_json_value(out)?, summary))
            }
            "verge_select_proxy" => {
                let parsed: SelectProxyArgs = parse_args(args)?;
                let out = self
                    .backend
                    .select_proxy(auth.clone(), parsed.group, parsed.proxy)
                    .await?;
                let summary = format!("Switched {} -> {}", out.group, out.proxy);
                Ok((to_json_value(out)?, summary))
            }
            "verge_select_fastest_proxy" => {
                let parsed: SelectFastestProxyArgs = parse_args(args)?;
                let retest = parsed.retest.unwrap_or(true);
                let out = self
                    .backend
                    .select_fastest_proxy(auth.clone(), parsed.group, retest)
                    .await?;
                let summary = format!(
                    "Switched {} -> {} ({}ms)",
                    out.group, out.selected_proxy, out.delay_ms
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_close_connections" => {
                let parsed: CloseConnectionsArgs = parse_args(args)?;
                let id = parsed
                    .id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let host = parsed
                    .host
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                if id.is_none() && host.is_none() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "verge_close_connections requires at least one of 'id' or 'host' to prevent closing all connections",
                    ));
                }
                let out = self
                    .backend
                    .close_connections(auth.clone(), id, host)
                    .await?;
                let summary = format!("Closed {} connection(s)", out.closed_count);
                Ok((to_json_value(out)?, summary))
            }
            "verge_switch_profile" => {
                let parsed: SwitchProfileArgs = parse_args(args)?;
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let name_arg = parsed
                    .name
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                if profile_id.is_none() && name_arg.is_none() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "verge_switch_profile requires either 'profile_id' or 'name'",
                    ));
                }
                let out = self
                    .backend
                    .switch_profile(auth.clone(), profile_id, name_arg)
                    .await?;
                let summary = format!("Switched active profile to {}", out.profile_name);
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_profile" => {
                let parsed: UpdateProfileArgs = parse_args(args)?;
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .update_profile(auth.clone(), profile_id)
                    .await?;
                let summary = format!("Refreshed remote profile {}", out.profile_name);
                Ok((to_json_value(out)?, summary))
            }
            "verge_add_rule" => {
                let parsed: AddRuleArgs = parse_args(args)?;
                let dry_run = parsed.dry_run.unwrap_or(false);
                let out = self
                    .backend
                    .add_rule(auth.clone(), parsed.rule, dry_run)
                    .await?;
                let summary = if out.dry_run {
                    format!("Previewed pinned rule {}", out.rule)
                } else {
                    format!("Pinned rule {}", out.rule)
                };
                Ok((to_json_value(out)?, summary))
            }
            "verge_merge_apply" => {
                let parsed: MergeYamlArgs = parse_args(args)?;
                let out = self.backend.merge_apply(auth.clone(), parsed.yaml).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_pipeline_get" => {
                let parsed: PipelineGetArgs = parse_args(args)?;
                let (scope, profile_id) =
                    normalize_pipeline_scope(&parsed.scope, parsed.profile_id, false)?;
                let out = self.backend.pipeline_get(scope, profile_id).await?;
                let summary = format!(
                    "Loaded {} pipeline ({} steps, enabled={})",
                    out.scope, out.step_count, out.enabled
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_pipeline_upsert_step" => {
                let parsed: PipelineUpsertStepArgs = parse_args(args)?;
                let (scope, profile_id) =
                    normalize_pipeline_scope(&parsed.scope, parsed.profile_id, false)?;
                let expected_revision = parsed
                    .expected_revision
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .pipeline_upsert_step(
                        auth.clone(),
                        scope,
                        profile_id,
                        parsed.step,
                        parsed.position,
                        expected_revision,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_pipeline_remove_step" => {
                let parsed: PipelineRemoveStepArgs = parse_args(args)?;
                let (scope, profile_id) =
                    normalize_pipeline_scope(&parsed.scope, parsed.profile_id, false)?;
                let step_id = parsed.step_id.trim().to_owned();
                if step_id.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "step_id must not be empty",
                    ));
                }
                let expected_revision = parsed
                    .expected_revision
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .pipeline_remove_step(
                        auth.clone(),
                        scope,
                        profile_id,
                        step_id,
                        expected_revision,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_pipeline_reorder" => {
                let parsed: PipelineReorderArgs = parse_args(args)?;
                let (scope, profile_id) =
                    normalize_pipeline_scope(&parsed.scope, parsed.profile_id, false)?;
                let expected_revision = parsed
                    .expected_revision
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .pipeline_reorder(
                        auth.clone(),
                        scope,
                        profile_id,
                        parsed.step_ids,
                        expected_revision,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_pipeline_preview" => {
                let parsed: PipelinePreviewArgs = parse_args(args)?;
                let (scope, profile_id) =
                    normalize_pipeline_scope(&parsed.scope, parsed.profile_id, true)?;
                if parsed.pipeline_yaml.is_none() && parsed.steps.is_none() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "verge_pipeline_preview requires either 'pipeline_yaml' or 'steps'",
                    ));
                }
                if parsed.pipeline_yaml.is_some() && parsed.steps.is_some() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "verge_pipeline_preview accepts either 'pipeline_yaml' or 'steps', not both",
                    ));
                }
                let out = self
                    .backend
                    .pipeline_preview(scope, profile_id, parsed.pipeline_yaml, parsed.steps)
                    .await?;
                let summary = format!(
                    "Previewed {} pipeline on {} ({} changed keys, mihomo_valid={})",
                    out.scope,
                    out.profile_name,
                    out.changed_keys.len(),
                    out.mihomo_valid
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_nodes_list" => {
                let parsed: NodesListArgs = parse_args(args)?;
                let source = parsed
                    .source
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("all")
                    .to_ascii_lowercase();
                if !matches!(
                    source.as_str(),
                    "all" | "manual" | "subscription" | "provider"
                ) {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "source must be 'all', 'manual', 'subscription', or 'provider'",
                    ));
                }
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let include_hidden = parsed.include_hidden.unwrap_or(false);
                let out = self
                    .backend
                    .nodes_list(source, profile_id, include_hidden)
                    .await?;
                let summary = format!(
                    "Listed {} node(s) (source={}, hidden_filtered={})",
                    out.total_count, out.source, out.hidden_filtered_count
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_node_upsert" => {
                let parsed: NodeUpsertArgs = parse_args(args)?;
                let input = McpNodeUpsertInput {
                    node_id: parsed
                        .node_id
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                    display_name: parsed.display_name,
                    tags: parsed.tags,
                    uri: parsed
                        .uri
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                    yaml: parsed.yaml.filter(|s| !s.trim().is_empty()),
                    proxy: parsed.proxy,
                    expected_revision: parsed.expected_revision,
                };
                let out = self.backend.node_upsert(auth.clone(), input).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_node_set_hidden" => {
                let parsed: NodeSetHiddenArgs = parse_args(args)?;
                let node_id = parsed
                    .node_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let node_ref = parsed
                    .node_ref
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                if node_id.is_some() == node_ref.is_some() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "verge_node_set_hidden requires exactly one of 'node_id' or 'node_ref'",
                    ));
                }
                let out = self
                    .backend
                    .node_set_hidden(
                        auth.clone(),
                        node_id,
                        node_ref,
                        parsed.hidden,
                        parsed.expected_revision,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_node_delete" => {
                let parsed: NodeDeleteArgs = parse_args(args)?;
                let node_id = parsed.node_id.trim().to_owned();
                if node_id.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "node_id must not be empty",
                    ));
                }
                let confirmed = parsed.confirmed.unwrap_or(false);
                let out = self
                    .backend
                    .node_delete(auth.clone(), node_id, parsed.expected_revision, confirmed)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_node_probe_ip" => {
                let parsed: NodeProbeIpArgs = parse_args(args)?;
                let input = McpNodeProbeIpInput {
                    node_ids: parsed.node_ids,
                    node_refs: parsed.node_refs,
                    dialers: parsed.dialers,
                    profile_id: parsed
                        .profile_id
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                    timeout_secs: parsed.timeout_secs,
                };
                let out = self.backend.node_probe_ip(auth.clone(), input).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_compose_profile" => {
                let parsed: ComposeProfileArgs = parse_args(args)?;
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .compose_profile(
                        auth.clone(),
                        profile_id,
                        parsed.name,
                        parsed.recipe,
                        parsed.dry_run.unwrap_or(false),
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_get_profile_detail" => {
                let parsed: ProfileDetailArgs = parse_args(args)?;
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let name_arg = parsed
                    .name
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let section = parsed
                    .section
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .get_profile_detail(profile_id, name_arg, section, parsed.max_chars)
                    .await?;
                let summary = format!("Loaded redacted detail for profile {}", out.name);
                Ok((to_json_value(out)?, summary))
            }
            "verge_get_global_layers" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.get_global_layers().await?;
                let summary = format!(
                    "Loaded global layers ({} merge rules, script_enabled={})",
                    out.merge_rule_count, out.global_script_enabled
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_preview_profile_merged" => {
                let parsed: ProfileDetailArgs = parse_args(args)?;
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let name_arg = parsed
                    .name
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let section = parsed
                    .section
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .preview_profile_merged(profile_id, name_arg, section, parsed.max_chars)
                    .await?;
                let summary = format!(
                    "Previewed merged profile {} (mihomo_valid={})",
                    out.profile_name, out.mihomo_valid
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_preview_script" => {
                let parsed: PreviewScriptArgs = parse_args(args)?;
                let scope = parsed.scope.trim().to_ascii_lowercase();
                if !matches!(scope.as_str(), "profile" | "global") {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "scope must be 'profile' or 'global'",
                    ));
                }
                let profile_id = parsed
                    .profile_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                if scope == "profile" && profile_id.is_none() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "profile_id is required when scope is 'profile'",
                    ));
                }
                let enabled = parsed.enabled.unwrap_or(true);
                let out = self
                    .backend
                    .preview_script(scope, profile_id, parsed.script, enabled)
                    .await?;
                let summary = format!(
                    "Previewed {} script on {} (mihomo_valid={})",
                    out.scope, out.profile_name, out.mihomo_valid
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_create_local_profile" => {
                let parsed: CreateLocalProfileArgs = parse_args(args)?;
                let activate = parsed.activate.unwrap_or(false);
                let out = self
                    .backend
                    .create_local_profile(auth.clone(), parsed.name, parsed.yaml, activate)
                    .await?;
                let summary = format!("Created local profile {}", out.name);
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_profile_yaml" => {
                let parsed: UpdateProfileYamlArgs = parse_args(args)?;
                let allow_remote = parsed.allow_remote_overwrite.unwrap_or(false);
                let out = self
                    .backend
                    .update_profile_yaml(auth.clone(), parsed.profile_id, parsed.yaml, allow_remote)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_set_profile_script" => {
                let parsed: SetProfileScriptArgs = parse_args(args)?;
                let out = self
                    .backend
                    .set_profile_script(
                        auth.clone(),
                        parsed.profile_id,
                        parsed.script,
                        parsed.enabled,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_set_global_script" => {
                let parsed: SetGlobalScriptArgs = parse_args(args)?;
                let out = self
                    .backend
                    .set_global_script(auth.clone(), parsed.script, parsed.enabled)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_profile_meta" => {
                let parsed: UpdateProfileMetaArgs = parse_args(args)?;
                let out = self
                    .backend
                    .update_profile_meta(
                        auth.clone(),
                        parsed.profile_id,
                        parsed.name,
                        parsed.auto_update_enabled,
                        parsed.update_interval_minutes,
                    )
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_delete_profile" => {
                let parsed: DeleteProfileArgs = parse_args(args)?;
                let confirmed = parsed.confirmed.unwrap_or(false);
                let out = self
                    .backend
                    .delete_profile(auth.clone(), parsed.profile_id, confirmed)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_network_settings" => {
                let parsed: UpdateNetworkSettingsArgs = parse_args(args)?;
                let input = McpUpdateNetworkSettingsInput {
                    mixed_port: parsed.mixed_port,
                    allow_lan: parsed.allow_lan,
                    ipv6: parsed.ipv6,
                    unified_delay: parsed.unified_delay,
                    log_level: parsed.log_level,
                    system_proxy_enabled: parsed.system_proxy_enabled,
                    tun_enabled: parsed.tun_enabled,
                    dns_override_enabled: parsed.dns_override_enabled,
                    dns_yaml: parsed.dns_yaml,
                    confirmed: parsed.confirmed,
                };
                let out = self
                    .backend
                    .update_network_settings(auth.clone(), input)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_revert_last_change" => {
                let parsed: RevertLastChangeArgs = parse_args(args)?;
                let snapshot_id = parsed
                    .snapshot_id
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());
                let out = self
                    .backend
                    .revert_last_change(auth.clone(), snapshot_id)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_get_system_proxy" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.get_system_proxy().await?;
                let summary = format!(
                    "Loaded system proxy state (enabled={}, services={})",
                    out.state.enabled,
                    out.state.services.len()
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_system_proxy" => {
                let parsed: UpdateSystemProxyArgs = parse_args(args)?;
                let input = McpUpdateSystemProxyInput {
                    enabled: parsed.enabled,
                    host: parsed.host,
                    bypass: parsed.bypass,
                    add_bypass: parsed.add_bypass,
                    remove_bypass: parsed.remove_bypass,
                    use_default_bypass: parsed.use_default_bypass,
                    validate_bypass: parsed.validate_bypass,
                    pac_mode: parsed.pac_mode,
                    pac_script: parsed.pac_script,
                    guard_enabled: parsed.guard_enabled,
                    guard_interval_secs: parsed.guard_interval_secs,
                    confirmed: parsed.confirmed,
                };
                let out = self
                    .backend
                    .update_system_proxy(auth.clone(), input)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_get_automation" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.get_automation().await?;
                let summary = format!(
                    "Loaded automation state (failover={}, scenes={})",
                    out.failover_policy.enabled,
                    out.network_scenes.len()
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_automation" => {
                let parsed: UpdateAutomationArgs = parse_args(args)?;
                let input = McpUpdateAutomationInput {
                    observe_enabled: parsed.observe_enabled,
                    active_probes_enabled: parsed.active_probes_enabled,
                    failover_policy: parsed.failover_policy,
                    network_scenes: parsed.network_scenes,
                    upsert_scene: parsed.upsert_scene,
                    delete_scene_id: parsed.delete_scene_id,
                    confirmed: parsed.confirmed,
                };
                let out = self.backend.update_automation(auth.clone(), input).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_revert_failover" => {
                let parsed: RevertFailoverArgs = parse_args(args)?;
                let event_id = parsed.event_id.trim().to_owned();
                if event_id.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "event_id must be non-empty",
                    ));
                }
                let out = self.backend.revert_failover(auth.clone(), event_id).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_tailscale_settings" => {
                let parsed: UpdateTailscaleSettingsArgs = parse_args(args)?;
                let input = McpUpdateTailscaleSettingsInput {
                    enabled: parsed.enabled,
                    hostname: parsed.hostname,
                    route_ips: parsed.route_ips,
                    magic_dns: parsed.magic_dns,
                    subnets: parsed.subnets,
                    exit_node: parsed.exit_node,
                    clear_exit_node: parsed.clear_exit_node,
                    confirmed: parsed.confirmed,
                };
                let out = self
                    .backend
                    .update_tailscale_settings(auth.clone(), input)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_get_app_settings" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.get_app_settings().await?;
                Ok((to_json_value(out)?, "Loaded application settings".into()))
            }
            "verge_update_app_settings" => {
                let parsed: UpdateAppSettingsArgs = parse_args(args)?;
                let input = McpUpdateAppSettingsInput {
                    theme: parsed.theme,
                    language: parsed.language,
                    log_limit: parsed.log_limit,
                    global_hotkey: parsed.global_hotkey,
                    clear_global_hotkey: parsed.clear_global_hotkey,
                    tailremote_targets: parsed.tailremote_targets,
                };
                let out = self
                    .backend
                    .update_app_settings(auth.clone(), input)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "verge_check_app_update" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.check_app_update().await?;
                let summary = format!(
                    "Checked app update (latest={}, available={})",
                    out.latest_version, out.update_available
                );
                Ok((to_json_value(out)?, summary))
            }
            "verge_update_geodata" => {
                let parsed: UpdateGeoDataArgs = parse_args(args)?;
                let confirmed = parsed.confirmed.unwrap_or(false);
                let out = self
                    .backend
                    .update_geodata(auth.clone(), parsed.kind, confirmed)
                    .await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "tap_status" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.tap_status().await?;
                let summary = if out.running {
                    format!(
                        "MitM capture running (flows={}, commit_seq={})",
                        out.capture_count, out.commit_seq
                    )
                } else {
                    "MitM capture is not running".into()
                };
                Ok((to_json_value(out)?, summary))
            }
            "tap_list_flows" => {
                let parsed: TapListFlowsArgs = parse_args(args)?;
                let limit = validate_tap_limit(parsed.limit)?;
                validate_tap_cursor(parsed.cursor)?;
                let host = parsed
                    .host
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty());
                let kind = validate_tap_kind(parsed.kind)?;
                let has_filter = host.is_some() || kind.is_some();
                let (out, _) = self
                    .scoped_tap_read(auth, parsed.instance_id.clone(), || {
                        self.backend
                            .tap_list_flows(limit, parsed.cursor, host, kind)
                    })
                    .await?;

                let count = out.flows.len();
                let summary = if has_filter {
                    format!("Listed {count} MitM flows (filtered)")
                } else {
                    format!("Listed {count} MitM flows")
                };
                Ok((to_json_value(out)?, summary))
            }
            "tap_wait_events" => {
                let parsed: super::backend::TapWaitArgs = parse_args(args)?;
                let target = parsed
                    .flow_id
                    .map(|id| format!(" #{id}"))
                    .unwrap_or_default();
                let (out, _) = self
                    .scoped_tap_read(auth, parsed.instance_id.clone(), || {
                        self.backend.tap_wait_events(parsed)
                    })
                    .await?;

                Ok((
                    to_json_value(out)?,
                    format!("Waited for MitM progress{target}"),
                ))
            }
            "tap_get_flow" => {
                let parsed: TapGetFlowArgs = parse_args(args)?;
                if parsed.id <= 0 {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "flow id must be a positive integer",
                    ));
                }
                let (out, instance) = self
                    .scoped_tap_read(auth, parsed.instance_id.clone(), || {
                        self.backend.tap_get_flow(parsed.id)
                    })
                    .await?;

                let summary = format!("MitM[{instance}] flow #{} metadata", out.id);
                Ok((to_json_value(out)?, summary))
            }
            "tap_search_flows" => {
                let parsed: TapSearchFlowsArgs = parse_args(args)?;
                let host = parsed.host.trim().to_owned();
                if host.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "host must be non-empty",
                    ));
                }
                let limit = validate_tap_limit(parsed.limit)?;
                validate_tap_cursor(parsed.cursor)?;
                let (out, _) = self
                    .scoped_tap_read(auth, parsed.instance_id.clone(), || {
                        self.backend.tap_search_flows(host, limit, parsed.cursor)
                    })
                    .await?;

                let count = out.flows.len();
                Ok((
                    to_json_value(out)?,
                    format!("Searched MitM flows ({count} matched, host filter applied)"),
                ))
            }
            "tap_get_config" => {
                let _: EmptyArgs = parse_args(args)?;
                let out = self.backend.tap_get_config().await?;
                let summary = format!(
                    "Read MitM config (running={}, scope_mode={}, upstream_mode={})",
                    out.running, out.scope_mode, out.upstream_mode
                );
                Ok((to_json_value(out)?, summary))
            }
            "tap_update_scope" => {
                let parsed: TapUpdateScopeArgs = parse_args(args)?;
                let input = McpTapUpdateScopeInput {
                    add_domains: parsed.add_domains,
                    remove_domains: parsed.remove_domains,
                    add_processes: parsed.add_processes,
                    remove_processes: parsed.remove_processes,
                    add_bypass_hosts: parsed.add_bypass_hosts,
                    remove_bypass_hosts: parsed.remove_bypass_hosts,
                    scope_mode: parsed.scope_mode,
                    upstream_mode: parsed.upstream_mode,
                    block_quic: parsed.block_quic,
                    storage_mb: parsed.storage_mb,
                    confirmed: parsed.confirmed,
                };
                let out = self.backend.tap_update_scope(auth.clone(), input).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "tap_control" => {
                let mut parsed: TapControlArgs = parse_args(args)?;
                parsed.action = validate_tap_control_action(&parsed.action)?;
                parsed.validate()?;
                let out = self.backend.tap_control(auth.clone(), parsed).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "tap_inspect_flow" => {
                let mut parsed: super::backend::TapInspectFlowArgs = parse_args(args)?;
                parsed.normalize()?;
                let summary = format!("({})", parsed.parts().join(", "));
                let (out, instance) = self
                    .scoped_tap_read(auth, parsed.instance_id.clone(), || {
                        self.backend.tap_inspect_flow(parsed)
                    })
                    .await?;

                let payload = to_json_value(out)?;
                let bytes = payload.to_string().len();
                let audit = format!(
                    "MitM[{instance}] flow #{} {summary}, {bytes} bytes",
                    payload["id"]
                );
                Ok((payload, audit))
            }
            "tap_get_rules" => {
                let options: TapGetRulesArgs = parse_args(args)?;
                let mut out = self.backend.tap_get_rules().await?;
                redact_tap_rules(&mut out, options);
                let summary = format!(
                    "Read MitM rules ({} groups, {} breakpoints)",
                    out.groups.len(),
                    out.breakpoints.len()
                );
                Ok((to_json_value(out)?, summary))
            }
            "tap_update_rules" => {
                let parsed: TapUpdateRulesArgs = parse_args(args)?;
                if let Some(ref breakpoints) = parsed.breakpoints {
                    for bp in breakpoints {
                        let stage = bp.stage.trim().to_ascii_lowercase();
                        if !matches!(stage.as_str(), "" | "request" | "response") {
                            return Err(AppError::new(
                                ErrorCode::InvalidInput,
                                "breakpoint stage must be \"request\" or \"response\"",
                            ));
                        }
                    }
                }
                let input = McpTapUpdateRulesInput {
                    groups: parsed.groups,
                    values: parsed.values,
                    breakpoints: parsed.breakpoints,
                };
                let mut out = self.backend.tap_update_rules(auth.clone(), input).await?;
                redact_tap_rules(
                    &mut out.ruleset,
                    TapGetRulesArgs {
                        include_operations: false,
                        include_value_names: false,
                    },
                );
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            "tap_compose" => {
                let parsed: TapComposeArgs = parse_args(args)?;
                let url = validate_tap_compose_url(&parsed.url)?;
                let method = validate_tap_compose_method(parsed.method)?;
                let input = McpTapComposeInput {
                    url,
                    method,
                    headers: parsed.headers,
                    body: parsed.body,
                    confirmed: parsed.confirmed,
                };
                let out = self.backend.tap_compose(auth.clone(), input).await?;
                let summary = out.summary.clone();
                Ok((to_json_value(out)?, summary))
            }
            other => Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("unknown tool: {other}"),
            )),
        }
    }
}

fn validate_tap_limit(limit: Option<usize>) -> Result<usize, AppError> {
    let value = limit.unwrap_or(DEFAULT_TAP_FLOWS_LIMIT);
    if !(1..=MAX_TAP_FLOWS_LIMIT).contains(&value) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("limit must be between 1 and {MAX_TAP_FLOWS_LIMIT}"),
        ));
    }
    Ok(value)
}

fn validate_tap_cursor(cursor: Option<i64>) -> Result<(), AppError> {
    if let Some(value) = cursor
        && value < 0
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "cursor must be non-negative",
        ));
    }
    Ok(())
}

fn validate_tap_kind(kind: Option<String>) -> Result<Option<String>, AppError> {
    let Some(raw) = kind else {
        return Ok(None);
    };
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    match normalized.as_str() {
        "errors" | "matched" | "sse" | "api" => Ok(Some(normalized)),
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            "kind must be one of: errors, matched, sse, api",
        )),
    }
}

fn validate_tap_control_action(raw: &str) -> Result<String, AppError> {
    let normalized = raw.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "start" | "renew" | "stop" | "pause" | "resume" | "clear_flows" => Ok(normalized),
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            "action must be one of: start, renew, stop, pause, resume, clear_flows",
        )),
    }
}

fn validate_tap_compose_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "url must be a valid http:// or https:// URL without control characters",
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            "url must be a valid http:// or https:// URL",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none_or(|host| host.is_empty())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "url must use http:// or https:// and include a host",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "url must not embed username or password credentials",
        ));
    }
    Ok(trimmed.to_owned())
}

fn validate_tap_compose_method(method: Option<String>) -> Result<Option<String>, AppError> {
    let Some(raw) = method else {
        return Ok(None);
    };
    let trimmed = raw.trim().to_ascii_uppercase();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_uppercase() || b == b'-') || trimmed.len() > 16 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "method must be a valid HTTP method token",
        ));
    }
    Ok(Some(trimmed))
}

fn safe_audit_error_summary(tool_name: &str, write_action: bool, error: &AppError) -> String {
    if tool_name.starts_with("tap_") || (write_action && error.code == ErrorCode::InvalidInput) {
        return match error.code {
            ErrorCode::InvalidInput => format!("Invalid parameters for {tool_name}"),
            ErrorCode::PermissionDenied => format!("Permission denied for {tool_name}"),
            ErrorCode::NotFound => format!("Requested resource not found for {tool_name}"),
            ErrorCode::Conflict => format!("Precondition conflict for {tool_name}"),
            ErrorCode::RequestTimeout => format!("Request timed out for {tool_name}"),
            _ => format!("Tool {tool_name} failed ({:?})", error.code),
        };
    }
    error.message.clone()
}

fn parse_args<T: DeserializeOwned>(args: Map<String, Value>) -> Result<T, AppError> {
    serde_json::from_value(Value::Object(args)).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            "invalid arguments: malformed, missing, or unrecognized tool parameters",
        )
    })
}

fn to_json_value<T: Serialize>(value: T) -> Result<Value, AppError> {
    serde_json::to_value(value).map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))
}

fn tool_ok_result(payload: Value) -> CallToolResult {
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    let mut result = CallToolResult::structured(payload);
    result.content = vec![ContentBlock::text(text)];
    result
}

fn tool_error_result(error: &AppError) -> CallToolResult {
    let payload = json!({
        "code": error.code,
        "message": error.message
    });
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| error.message.clone());
    let mut result = CallToolResult::structured_error(payload);
    result.content = vec![ContentBlock::text(text)];
    result
}

fn redact_tap_rules(out: &mut McpTapRulesetOutput, options: TapGetRulesArgs) {
    for group in &mut out.groups {
        group.source = if options.include_operations {
            group
                .source
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .flat_map(|line| line.split_whitespace().skip(1))
                .filter_map(|word| word.split_once("://"))
                .map(|(op, _)| op.to_ascii_lowercase())
                .filter(|op| {
                    matches!(
                        op.as_str(),
                        "reqheaders"
                            | "resheaders"
                            | "resbody"
                            | "resdelay"
                            | "statuscode"
                            | "http"
                            | "https"
                            | "file"
                            | "proxy"
                            | "break"
                    )
                })
                .take(256)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            String::new()
        };
    }
    for bp in &mut out.breakpoints {
        bp.pattern.clear();
    }
    if options.include_value_names {
        for value in out.values.values_mut() {
            *value = "[REDACTED]".into();
        }
    } else {
        out.values.clear();
    }
}

fn normalize_pipeline_scope(
    raw_scope: &str,
    raw_profile_id: Option<String>,
    allow_global_target_profile: bool,
) -> Result<(String, Option<String>), AppError> {
    let scope = raw_scope.trim().to_ascii_lowercase();
    if !matches!(scope.as_str(), "global" | "profile") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "scope must be 'global' or 'profile'",
        ));
    }
    let profile_id = raw_profile_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if scope == "global" && !allow_global_target_profile && profile_id.is_some() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "profile_id must be omitted when scope is 'global'",
        ));
    }
    Ok((scope, profile_id))
}

#[cfg(test)]
mod pipeline_schema_tests {
    use super::*;

    fn collect_refs(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
                    out.push(reference.to_owned());
                }
                for child in map.values() {
                    collect_refs(child, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_refs(item, out);
                }
            }
            _ => {}
        }
    }

    fn assert_all_local_refs_resolve(schema: &Value) {
        let defs = schema
            .get("$defs")
            .and_then(Value::as_object)
            .expect("schema must contain $defs");
        let mut refs = Vec::new();
        collect_refs(schema, &mut refs);
        assert!(!refs.is_empty(), "expected typed $ref entries in schema");
        for reference in refs {
            let target = reference
                .strip_prefix("#/$defs/")
                .unwrap_or_else(|| panic!("unexpected non-local $ref '{reference}'"));
            assert!(
                defs.contains_key(target),
                "dangling $ref '{reference}' not found in $defs"
            );
        }
    }

    #[test]
    fn mcp_pipeline_tool_input_schemas_reuse_typed_pipeline_step_and_resolve_all_refs() {
        let upsert_schema = Value::Object((*schema_for_type::<PipelineUpsertStepArgs>()).clone());
        assert_all_local_refs_resolve(&upsert_schema);
        assert_eq!(
            upsert_schema["properties"]["step"]["$ref"].as_str(),
            Some("#/$defs/pipelineStep")
        );
        let upsert_required = upsert_schema["required"].as_array().unwrap();
        assert!(upsert_required.iter().any(|v| v.as_str() == Some("step")));
        let upsert_defs = upsert_schema["$defs"].as_object().unwrap();
        assert_eq!(
            upsert_defs["pipelineStep"]["oneOf"]
                .as_array()
                .unwrap()
                .len(),
            9
        );
        assert_eq!(
            upsert_defs["jsStep"]["properties"]["op"]["const"].as_str(),
            Some("js")
        );
        assert!(upsert_defs["jsWith"]["properties"].get("code").is_some());
        assert!(upsert_defs["jsWith"]["properties"].get("file").is_some());

        let preview_schema = Value::Object((*schema_for_type::<PipelinePreviewArgs>()).clone());
        assert_all_local_refs_resolve(&preview_schema);
        assert_eq!(
            preview_schema["properties"]["steps"]["items"]["$ref"].as_str(),
            Some("#/$defs/pipelineStep")
        );
        let preview_required = preview_schema["required"].as_array().unwrap();
        assert!(
            !preview_required.iter().any(|v| v.as_str() == Some("steps")),
            "PipelinePreviewArgs::steps must remain optional"
        );
    }
}
