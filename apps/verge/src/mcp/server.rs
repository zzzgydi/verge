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
        McpAddRuleOutput, McpBackend, McpCloseConnectionsOutput, McpConnectionsOutput,
        McpDelayTestOutput, McpDiagnosticsReportOutput, McpDoctorOutput, McpExplainRuleOutput,
        McpGroupDelayOutput, McpLogsOutput, McpMergeApplyOutput, McpMergePreviewOutput,
        McpProfilesOutput, McpProxiesOutput, McpRulesOutput, McpSelectFastestProxyOutput,
        McpSelectProxyOutput, McpSetModeOutput, McpStatusOutput, McpSwitchProfileOutput,
        McpTailscaleStatusOutput, McpUpdateProfileOutput,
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
    /// Structured MergeConfig YAML document (`rules: [{key, op, ...}]`).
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
            "Get Verge core status, Mihomo version, run mode, listen ports, system proxy/TUN status, and active profile summary (redacted).",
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
            "List active Mihomo connections with optional host, proxy chain, and limit filters.",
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
            "Read recent redacted logs from the Verge daemon ring buffer.",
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
            "Inspect Verge Tailscale routing/connection status and non-sensitive node summary (never exposes auth keys).",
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
            "Preview a redacted diff of changed top-level keys on the active profile for a candidate MergeConfig YAML without saving.",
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
            "Validate and atomically apply a MergeConfig YAML for safe routing/runtime keys (listeners, DNS, TUN, external-controller are strictly blocked) with automatic rollback.",
            schema_for_type::<MergeYamlArgs>(),
        )
        .with_output_schema::<McpMergeApplyOutput>()
        .annotate(write_annotations("Apply Merge Config", false, true, false)),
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
                "Verge local proxy diagnostics and controlled routing MCP server. Read-only diagnostics require verge:read; write actions require verge:write and ReadWrite mode enabled in Verge Settings.",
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
        if self.get_tool(&name).is_none() {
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

        let execution = self.execute_tool(&name, &args, &auth).await;
        match execution {
            Ok((payload, summary)) => {
                self.state.record_audit(
                    &auth,
                    McpCallKind::Tool,
                    &name,
                    write_action,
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
                    error.message.clone(),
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
    async fn execute_tool(
        &self,
        name: &str,
        args: &Map<String, Value>,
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
                let out = self
                    .backend
                    .connections(parsed.host, parsed.chain, limit)
                    .await?;
                let count = out.connections.len();
                Ok((to_json_value(out)?, format!("Listed {count} connections")))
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
                let out = self.backend.logs(parsed.level, limit).await?;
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
            other => Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("unknown tool: {other}"),
            )),
        }
    }
}

fn parse_args<T: DeserializeOwned>(args: &Map<String, Value>) -> Result<T, AppError> {
    serde_json::from_value(Value::Object(args.clone())).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid arguments: {error}"),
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
