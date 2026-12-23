use std::{
    sync::{Arc, mpsc::Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::sync::oneshot;

use crate::{
    application::{ProfileFetcher as _, RuntimeControl as _, SystemProxyControl as _},
    cli::ops::{
        DEFAULT_DELAY_TIMEOUT_MS, DEFAULT_DELAY_URL, MAX_CONNECTIONS_LIMIT, MAX_DELAY_TIMEOUT_MS,
        MAX_RULES_LIMIT, MIN_DELAY_TIMEOUT_MS,
    },
    domain::{
        AppCommand, AppCommandOutput, AppError, CommandActor, CommandApproval, CommandContext,
        CommandRisk, ErrorCode, ProfileId, ProfileSource, RunMode, RuntimeCommand,
        SystemProxyState, TailscaleStatus, explain_rule, parse_explain_target, parse_pin_rule_spec,
    },
    mcp::backend::{
        BoxFutureResult, McpActiveProfileSummary, McpAddRuleOutput, McpBackend,
        McpCloseConnectionsOutput, McpConnectionEntry, McpConnectionsOutput, McpDelayTestOutput,
        McpDiagnosticsReportOutput, McpDoctorOutput, McpExplainRuleOutput, McpFailoverEventSummary,
        McpGroupDelayItem, McpGroupDelayOutput, McpLogItem, McpLogsOutput, McpMergeApplyOutput,
        McpMergeKeyChange, McpMergePreviewOutput, McpProfileSummary, McpProfilesOutput,
        McpProxiesOutput, McpProxyGroupSummary, McpProxyNodeSummary, McpRuleItem, McpRulesOutput,
        McpRulesSummaryOutput, McpRuntimeAuditSummary, McpSelectFastestProxyOutput,
        McpSelectProxyOutput, McpSetModeOutput, McpStatusOutput, McpSwitchProfileOutput,
        McpTailscaleStatusOutput, McpUpdateProfileOutput, build_rules_summary,
        summarize_report_for_mcp,
    },
    mcp::state::AuthContext,
    ui::UiRequest,
};

use super::{Backend, DaemonEvent, probe_tailscale, tray};

pub(super) enum DaemonMcpTask {
    Status(oneshot::Sender<Result<McpStatusOutput, AppError>>),
    Proxies(oneshot::Sender<Result<McpProxiesOutput, AppError>>),
    Connections {
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
        reply: oneshot::Sender<Result<McpConnectionsOutput, AppError>>,
    },
    Rules {
        query: Option<String>,
        limit: usize,
        reply: oneshot::Sender<Result<McpRulesOutput, AppError>>,
    },
    RulesSummary(oneshot::Sender<Result<McpRulesSummaryOutput, AppError>>),
    Logs {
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
        yaml: String,
        reply: oneshot::Sender<Result<McpUpdateProfileOutput, AppError>>,
    },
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

impl McpBackend for DaemonMcpBackend {
    fn status(&self) -> BoxFutureResult<McpStatusOutput> {
        self.dispatch(DaemonMcpTask::Status)
    }

    fn proxies(&self) -> BoxFutureResult<McpProxiesOutput> {
        self.dispatch(DaemonMcpTask::Proxies)
    }

    fn connections(
        &self,
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
    ) -> BoxFutureResult<McpConnectionsOutput> {
        self.dispatch(|reply| DaemonMcpTask::Connections {
            host,
            chain,
            limit,
            reply,
        })
    }

    fn rules(&self, query: Option<String>, limit: usize) -> BoxFutureResult<McpRulesOutput> {
        self.dispatch(|reply| DaemonMcpTask::Rules {
            query,
            limit,
            reply,
        })
    }

    fn rules_summary(&self) -> BoxFutureResult<McpRulesSummaryOutput> {
        self.dispatch(DaemonMcpTask::RulesSummary)
    }

    fn logs(&self, level: Option<String>, limit: usize) -> BoxFutureResult<McpLogsOutput> {
        self.dispatch(|reply| DaemonMcpTask::Logs {
            level,
            limit,
            reply,
        })
    }

    fn doctor(&self) -> BoxFutureResult<McpDoctorOutput> {
        self.dispatch(DaemonMcpTask::Doctor)
    }

    fn tailscale_status(&self) -> BoxFutureResult<McpTailscaleStatusOutput> {
        self.dispatch(DaemonMcpTask::TailscaleStatus)
    }

    fn profiles(&self) -> BoxFutureResult<McpProfilesOutput> {
        self.dispatch(DaemonMcpTask::Profiles)
    }

    fn delay_test(
        &self,
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpDelayTestOutput> {
        self.dispatch(|reply| DaemonMcpTask::DelayTest {
            proxy,
            url,
            timeout_ms,
            reply,
        })
    }

    fn test_group_delay(
        &self,
        group: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    ) -> BoxFutureResult<McpGroupDelayOutput> {
        self.dispatch(|reply| DaemonMcpTask::TestGroupDelay {
            group,
            url,
            timeout_ms,
            reply,
        })
    }

    fn explain_rule(&self, target: String) -> BoxFutureResult<McpExplainRuleOutput> {
        self.dispatch(|reply| DaemonMcpTask::ExplainRule { target, reply })
    }

    fn merge_preview(&self, yaml: String) -> BoxFutureResult<McpMergePreviewOutput> {
        self.dispatch(|reply| DaemonMcpTask::MergePreview { yaml, reply })
    }

    fn run_diagnostics(&self) -> BoxFutureResult<McpDiagnosticsReportOutput> {
        self.dispatch(DaemonMcpTask::RunDiagnostics)
    }

    fn set_mode(&self, auth: AuthContext, mode: RunMode) -> BoxFutureResult<McpSetModeOutput> {
        self.dispatch(|reply| DaemonMcpTask::SetMode { auth, mode, reply })
    }

    fn select_proxy(
        &self,
        auth: AuthContext,
        group: String,
        proxy: String,
    ) -> BoxFutureResult<McpSelectProxyOutput> {
        self.dispatch(|reply| DaemonMcpTask::SelectProxy {
            auth,
            group,
            proxy,
            reply,
        })
    }

    fn select_fastest_proxy(
        &self,
        auth: AuthContext,
        group: String,
        retest: bool,
    ) -> BoxFutureResult<McpSelectFastestProxyOutput> {
        self.dispatch(|reply| DaemonMcpTask::SelectFastestProxy {
            auth,
            group,
            retest,
            reply,
        })
    }

    fn close_connections(
        &self,
        auth: AuthContext,
        id: Option<String>,
        host: Option<String>,
    ) -> BoxFutureResult<McpCloseConnectionsOutput> {
        self.dispatch(|reply| DaemonMcpTask::CloseConnections {
            auth,
            id,
            host,
            reply,
        })
    }

    fn switch_profile(
        &self,
        auth: AuthContext,
        profile_id: Option<String>,
        name: Option<String>,
    ) -> BoxFutureResult<McpSwitchProfileOutput> {
        self.dispatch(|reply| DaemonMcpTask::SwitchProfile {
            auth,
            profile_id,
            name,
            reply,
        })
    }

    fn update_profile(
        &self,
        auth: AuthContext,
        profile_id: Option<String>,
    ) -> BoxFutureResult<McpUpdateProfileOutput> {
        self.dispatch(|reply| DaemonMcpTask::UpdateProfile {
            auth,
            profile_id,
            reply,
        })
    }

    fn add_rule(
        &self,
        auth: AuthContext,
        rule: String,
        dry_run: bool,
    ) -> BoxFutureResult<McpAddRuleOutput> {
        self.dispatch(|reply| DaemonMcpTask::AddRule {
            auth,
            rule,
            dry_run,
            reply,
        })
    }

    fn merge_apply(&self, auth: AuthContext, yaml: String) -> BoxFutureResult<McpMergeApplyOutput> {
        self.dispatch(|reply| DaemonMcpTask::MergeApply { auth, yaml, reply })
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
            thread::spawn(move || {
                let result = config.build_runtime().and_then(|mut runtime| {
                    let snapshot = runtime.connections()?;
                    let host_q = host
                        .as_deref()
                        .map(|v| v.trim().to_ascii_lowercase())
                        .filter(|v| !v.is_empty());
                    let chain_q = chain
                        .as_deref()
                        .map(|v| v.trim().to_ascii_lowercase())
                        .filter(|v| !v.is_empty());
                    let total_connections =
                        snapshot.connection_count.max(snapshot.connections.len());
                    let filtered: Vec<McpConnectionEntry> = snapshot
                        .connections
                        .into_iter()
                        .filter(|conn| {
                            if let Some(ref h) = host_q {
                                let ok = conn.host.to_ascii_lowercase().contains(h)
                                    || conn.destination.to_ascii_lowercase().contains(h);
                                if !ok {
                                    return false;
                                }
                            }
                            if let Some(ref c) = chain_q {
                                let ok = conn
                                    .chains
                                    .iter()
                                    .any(|item| item.to_ascii_lowercase().contains(c));
                                if !ok {
                                    return false;
                                }
                            }
                            true
                        })
                        .map(|conn| McpConnectionEntry {
                            id: conn.id,
                            network: conn.network,
                            host: conn.host,
                            destination: conn.destination,
                            upload: conn.upload,
                            download: conn.download,
                            start: conn.start,
                            rule: conn.rule,
                            rule_payload: conn.rule_payload,
                            chains: conn.chains,
                        })
                        .collect();
                    let matched_connections = filtered.len();
                    Ok(McpConnectionsOutput {
                        upload_total: snapshot.upload_total,
                        download_total: snapshot.download_total,
                        total_connections,
                        matched_connections,
                        connections: filtered.into_iter().take(limit).collect(),
                    })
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
            level,
            limit,
            reply,
        } => {
            let result = backend.recent_logs(level.as_deref(), limit).map(|logs| {
                let items: Vec<McpLogItem> = logs
                    .into_iter()
                    .map(|entry| McpLogItem {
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
            if !ts_settings.enabled {
                let _ = reply.send(Ok(McpTailscaleStatusOutput {
                    enabled: false,
                    state: "disabled".into(),
                    hostname: None,
                    exit_node: None,
                    dns_domains: Vec::new(),
                    has_login_url: false,
                    detail: Some("Tailscale outbound is disabled in Verge settings".into()),
                }));
                return;
            }
            let config = backend.config.clone();
            let tailscale = backend.engine.as_ref().map(|engine| {
                (
                    config.internal_socket(),
                    engine.supervisor.tailscale_monitor(),
                )
            });
            thread::spawn(move || {
                let hostname = Some(ts_settings.hostname.clone());
                let exit_node = ts_settings.exit_node.map(|ip| ip.to_string());
                let dns_domains = ts_settings
                    .subnets
                    .iter()
                    .map(ToString::to_string)
                    .collect();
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
                                dns_domains,
                                has_login_url: false,
                                detail: None,
                            },
                            TailscaleStatus::SignIn(_) => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "sign_in_required".into(),
                                hostname,
                                exit_node,
                                dns_domains,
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
                                dns_domains,
                                has_login_url: false,
                                detail: Some("Waiting for Tailnet administrator approval".into()),
                            },
                            TailscaleStatus::Authorized { ipv4 } => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "authorized".into(),
                                hostname,
                                exit_node,
                                dns_domains,
                                has_login_url: false,
                                detail: ipv4.map(|ip| format!("tailnet_ipv4={ip}")),
                            },
                            TailscaleStatus::Unconfirmed => McpTailscaleStatusOutput {
                                enabled: true,
                                state: "unconfirmed".into(),
                                hostname,
                                exit_node,
                                dns_domains,
                                has_login_url: false,
                                detail: None,
                            },
                        },
                        _ => McpTailscaleStatusOutput {
                            enabled: true,
                            state: "unknown".into(),
                            hostname,
                            exit_node,
                            dns_domains,
                            has_login_url: false,
                            detail: None,
                        },
                    },
                    Err(err) => McpTailscaleStatusOutput {
                        enabled: true,
                        state: "unavailable".into(),
                        hostname,
                        exit_node,
                        dns_domains,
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
                    let source_kind = match profile.source {
                        ProfileSource::Local => "local",
                        ProfileSource::Remote { .. } => "remote",
                    };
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
                let result = config.build_runtime().and_then(|mut runtime| {
                    let delay_ms = runtime.delay(&proxy, &url, timeout_ms)?;
                    Ok(McpDelayTestOutput {
                        proxy,
                        url,
                        timeout_ms,
                        delay_ms,
                    })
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
                crate::config::parse_merge_yaml(&yaml)?;
                let profile_id = backend.profiles.selected().cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::Conflict,
                        "no active profile is selected; select a profile before previewing merge YAML",
                    )
                })?;
                let res = backend.execute_profile_with_context(
                    AppCommand::PreviewMergeDiff {
                        id: profile_id,
                        yaml,
                    },
                    mcp_command_context(CommandRisk::ReadOnly),
                )?;
                let AppCommandOutput::MergePreviewDiff(diff) = res.output else {
                    return Err(AppError::new(
                        ErrorCode::PlatformFailed,
                        "unexpected output from merge preview",
                    ));
                };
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
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::SelectProfile {
                        id: target.id.clone(),
                    },
                )?;
                tray_state.invalidate();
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
                Ok(McpSwitchProfileOutput {
                    profile_id: target.id.as_str().to_owned(),
                    profile_name: target.name,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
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
            let Some(profile) = backend
                .profiles
                .list()
                .iter()
                .find(|p| p.id == target_id)
                .cloned()
            else {
                let _ = reply.send(Err(AppError::new(ErrorCode::NotFound, "Profile not found")));
                return;
            };
            let ProfileSource::Remote { url } = profile.source else {
                let _ = reply.send(Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Only remote subscription profiles can be refreshed",
                )));
                return;
            };
            let commit_tx = event_tx.clone();
            thread::spawn(move || {
                let fetched = crate::application::ReqwestProfileFetcher::new(
                    Duration::from_secs(20),
                    8 * 1024 * 1024,
                )
                .and_then(|mut fetcher| fetcher.fetch(&url, profile.user_agent.as_deref()));
                match fetched {
                    Ok(yaml) => {
                        let _ = commit_tx.send(DaemonEvent::McpCommit(Box::new(
                            DaemonMcpCommit::UpdateProfileYaml {
                                auth,
                                profile_id: profile.id,
                                profile_name: profile.name,
                                yaml,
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
                        next_merge_yaml,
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
                        let diff_res = backend.execute_profile_with_context(
                            AppCommand::PreviewMergeDiff {
                                id: pid,
                                yaml: next_merge_yaml,
                            },
                            mcp_command_context(CommandRisk::ReadOnly),
                        )?;
                        let AppCommandOutput::MergePreviewDiff(diff) = diff_res.output else {
                            return Err(AppError::new(
                                ErrorCode::PlatformFailed,
                                "unexpected output from redacted pin rule preview diff",
                            ));
                        };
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
                    return Ok(McpAddRuleOutput {
                        rule,
                        dry_run: true,
                        summary: res.summary,
                        preview_profile_id: profile_id.map(|id| id.as_str().to_owned()),
                        preview_diff,
                    });
                }
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::PinConnectionRule { request },
                )?;
                let applied_rule = match res.output {
                    AppCommandOutput::PinnedRule { rule } => rule,
                    _ => built_rule,
                };
                Ok(McpAddRuleOutput {
                    rule: applied_rule,
                    dry_run: false,
                    summary: res.summary,
                    preview_profile_id: None,
                    preview_diff: None,
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::MergeApply { auth, yaml, reply } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                crate::config::parse_merge_yaml(&yaml)?;
                backend.profiles.validate_agent_merge_update(&yaml)?;
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::UpdateMergeConfig { yaml },
                )?;
                Ok(McpMergeApplyOutput {
                    applied: true,
                    summary: res.summary,
                })
            })();
            let _ = reply.send(result);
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
            yaml,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                backend
                    .profiles
                    .validate_agent_profile_yaml_update(&profile_id, &yaml)?;
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::UpdateProfileYaml {
                        id: profile_id.clone(),
                        yaml,
                    },
                )?;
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
    let url = url.unwrap_or(DEFAULT_DELAY_URL).trim();
    if !(url.starts_with("http://") || url.starts_with("https://"))
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "delay-test URL must be a valid http:// or https:// URL",
        ));
    }
    let timeout_ms = timeout_ms.unwrap_or(DEFAULT_DELAY_TIMEOUT_MS);
    if !(MIN_DELAY_TIMEOUT_MS..=MAX_DELAY_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("timeout_ms must be between {MIN_DELAY_TIMEOUT_MS} and {MAX_DELAY_TIMEOUT_MS}"),
        ));
    }
    Ok((target.to_owned(), url.to_owned(), timeout_ms))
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
        .into_iter()
        .find(|entry| entry.name == group_name)
    else {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("Proxy group '{group_name}' not found"),
        ));
    };
    let members = group.members;
    let tested_count = members.len();
    let mut results = Vec::with_capacity(tested_count);
    for chunk in members.chunks(6) {
        let mut handles = Vec::with_capacity(chunk.len());
        for member in chunk {
            let cfg = config.clone();
            let node = member.clone();
            let probe_url = url.to_owned();
            handles.push(thread::spawn(move || {
                match cfg
                    .build_runtime()
                    .and_then(|mut rt| rt.delay(&node, &probe_url, timeout_ms))
                {
                    Ok(delay_ms) => McpGroupDelayItem {
                        proxy: node,
                        delay_ms: Some(delay_ms),
                        reachable: true,
                        error: None,
                    },
                    Err(err) => McpGroupDelayItem {
                        proxy: node,
                        delay_ms: None,
                        reachable: false,
                        error: Some(err.message),
                    },
                }
            }));
        }
        for handle in handles {
            if let Ok(item) = handle.join() {
                results.push(item);
            }
        }
    }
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
