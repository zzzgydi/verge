use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, mpsc::Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use crate::{
    application::{ProfileFetcher as _, RuntimeControl as _, SystemProxyControl as _},
    cli::ops::{
        DEFAULT_DELAY_TIMEOUT_MS, DEFAULT_DELAY_URL, MAX_CONNECTIONS_LIMIT, MAX_DELAY_TIMEOUT_MS,
        MAX_RULES_LIMIT, MIN_DELAY_TIMEOUT_MS,
    },
    domain::{
        AppCommand, AppCommandOutput, AppError, CommandActor, CommandApproval, CommandContext,
        CommandRisk, ErrorCode, NetworkSettings, Profile, ProfileId, ProfileSource, RunMode,
        RuntimeCommand, SystemProxyCommand, SystemProxyState, TailscaleStatus, UpdatePolicy,
        explain_rule, parse_explain_target, parse_pin_rule_spec,
    },
    mcp::backend::{
        BoxFutureResult, McpActiveProfileSummary, McpAddRuleOutput, McpBackend,
        McpCloseConnectionsOutput, McpConnectionEntry, McpConnectionsOutput,
        McpCreateLocalProfileOutput, McpDelayTestOutput, McpDeleteProfileOutput,
        McpDiagnosticsReportOutput, McpDoctorOutput, McpExplainRuleOutput, McpFailoverEventSummary,
        McpGlobalLayersOutput, McpGroupDelayItem, McpGroupDelayOutput, McpLogItem, McpLogsOutput,
        McpMergeApplyOutput, McpMergeKeyChange, McpMergePreviewOutput,
        McpMergedProfilePreviewOutput, McpNetworkSettingsSummary, McpPreviewScriptOutput,
        McpProfileDetailOutput, McpProfileSummary, McpProfilesOutput, McpProxiesOutput,
        McpProxyGroupSummary, McpProxyNodeSummary, McpRevertChangeOutput, McpRuleItem,
        McpRulesOutput, McpRulesSummaryOutput, McpRuntimeAuditSummary, McpScriptDiffSummary,
        McpSelectFastestProxyOutput, McpSelectProxyOutput, McpSetModeOutput, McpSetScriptOutput,
        McpStatusOutput, McpSwitchProfileOutput, McpTailscaleStatusOutput,
        McpUpdateNetworkSettingsInput, McpUpdateNetworkSettingsOutput, McpUpdateProfileMetaOutput,
        McpUpdateProfileOutput, McpUpdateProfileYamlOutput, build_rules_summary,
        summarize_report_for_mcp,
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

    fn get_profile_detail(
        &self,
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
    ) -> BoxFutureResult<McpProfileDetailOutput> {
        self.dispatch(|reply| DaemonMcpTask::GetProfileDetail {
            profile_id,
            name,
            section,
            max_chars,
            reply,
        })
    }

    fn get_global_layers(&self) -> BoxFutureResult<McpGlobalLayersOutput> {
        self.dispatch(DaemonMcpTask::GetGlobalLayers)
    }

    fn preview_profile_merged(
        &self,
        profile_id: Option<String>,
        name: Option<String>,
        section: Option<String>,
        max_chars: Option<usize>,
    ) -> BoxFutureResult<McpMergedProfilePreviewOutput> {
        self.dispatch(|reply| DaemonMcpTask::PreviewProfileMerged {
            profile_id,
            name,
            section,
            max_chars,
            reply,
        })
    }

    fn preview_script(
        &self,
        scope: String,
        profile_id: Option<String>,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpPreviewScriptOutput> {
        self.dispatch(|reply| DaemonMcpTask::PreviewScript {
            scope,
            profile_id,
            script,
            enabled,
            reply,
        })
    }

    fn create_local_profile(
        &self,
        auth: AuthContext,
        name: String,
        yaml: String,
        activate: bool,
    ) -> BoxFutureResult<McpCreateLocalProfileOutput> {
        self.dispatch(|reply| DaemonMcpTask::CreateLocalProfile {
            auth,
            name,
            yaml,
            activate,
            reply,
        })
    }

    fn update_profile_yaml(
        &self,
        auth: AuthContext,
        profile_id: String,
        yaml: String,
        allow_remote_overwrite: bool,
    ) -> BoxFutureResult<McpUpdateProfileYamlOutput> {
        self.dispatch(|reply| DaemonMcpTask::UpdateProfileYaml {
            auth,
            profile_id,
            yaml,
            allow_remote_overwrite,
            reply,
        })
    }

    fn set_profile_script(
        &self,
        auth: AuthContext,
        profile_id: String,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        self.dispatch(|reply| DaemonMcpTask::SetProfileScript {
            auth,
            profile_id,
            script,
            enabled,
            reply,
        })
    }

    fn set_global_script(
        &self,
        auth: AuthContext,
        script: String,
        enabled: bool,
    ) -> BoxFutureResult<McpSetScriptOutput> {
        self.dispatch(|reply| DaemonMcpTask::SetGlobalScript {
            auth,
            script,
            enabled,
            reply,
        })
    }

    fn update_profile_meta(
        &self,
        auth: AuthContext,
        profile_id: String,
        name: Option<String>,
        auto_update_enabled: Option<bool>,
        update_interval_minutes: Option<u64>,
    ) -> BoxFutureResult<McpUpdateProfileMetaOutput> {
        self.dispatch(|reply| DaemonMcpTask::UpdateProfileMeta {
            auth,
            profile_id,
            name,
            auto_update_enabled,
            update_interval_minutes,
            reply,
        })
    }

    fn delete_profile(
        &self,
        auth: AuthContext,
        profile_id: String,
        confirmed: bool,
    ) -> BoxFutureResult<McpDeleteProfileOutput> {
        self.dispatch(|reply| DaemonMcpTask::DeleteProfile {
            auth,
            profile_id,
            confirmed,
            reply,
        })
    }

    fn update_network_settings(
        &self,
        auth: AuthContext,
        input: McpUpdateNetworkSettingsInput,
    ) -> BoxFutureResult<McpUpdateNetworkSettingsOutput> {
        self.dispatch(|reply| DaemonMcpTask::UpdateNetworkSettings { auth, input, reply })
    }

    fn revert_last_change(
        &self,
        auth: AuthContext,
        snapshot_id: Option<String>,
    ) -> BoxFutureResult<McpRevertChangeOutput> {
        self.dispatch(|reply| DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id,
            reply,
        })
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
                backend.mcp.shared_state().revalidate_write(&auth)?;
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
                let previous_merge_yaml = backend.profiles.merge_yaml()?;
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::PinConnectionRule { request },
                )?;
                let applied_rule = match res.output {
                    AppCommandOutput::PinnedRule { rule } => rule,
                    _ => built_rule,
                };
                let after_fingerprint = compute_merge_config_fingerprint(backend)?;
                backend.mcp.shared_state().push_undo_snapshot(
                    "merge_config",
                    "global",
                    format!("Pinned rule {applied_rule}"),
                    after_fingerprint,
                    McpUndoPayload::MergeConfig {
                        previous_merge_yaml,
                    },
                );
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
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let previous_merge_yaml = backend.profiles.merge_yaml()?;
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::UpdateMergeConfig { yaml },
                )?;
                let after_fingerprint = compute_merge_config_fingerprint(backend)?;
                backend.mcp.shared_state().push_undo_snapshot(
                    "merge_config",
                    "global",
                    "Updated global merge configuration",
                    after_fingerprint,
                    McpUndoPayload::MergeConfig {
                        previous_merge_yaml,
                    },
                );
                Ok(McpMergeApplyOutput {
                    applied: true,
                    summary: res.summary,
                })
            })();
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
                let sensitive_refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let (yaml, yaml_truncated, total_yaml_chars, top_level_keys) =
                    crate::config::redact_yaml_str(
                        &raw_yaml,
                        &backend.config.secret,
                        &sensitive_refs,
                        section.as_deref(),
                        limit,
                    )?;
                let script = backend.profiles.script(Some(&profile.id))?;
                let (auto_update_enabled, update_interval_minutes) =
                    summarize_update_policy(&profile.update_policy);
                Ok(McpProfileDetailOutput {
                    id: profile.id.as_str().to_owned(),
                    name: profile.name,
                    source_kind: profile_source_kind(&profile.source).into(),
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
                    script_active: script.active.map(|src| backend.redact_log_text(&src)),
                    script_draft: backend.redact_log_text(&script.draft),
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::GetGlobalLayers(reply) => {
            let result = (|| {
                let raw_merge = backend.profiles.merge_yaml()?;
                let merge_rule_count = backend.profiles.merge().rules.len();
                let sensitive = backend.sensitive_values();
                let sensitive_refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let merge_yaml = crate::config::redact_merge_yaml_str(
                    &raw_merge,
                    &backend.config.secret,
                    &sensitive_refs,
                    DEFAULT_PROFILE_YAML_MAX_CHARS,
                )?;
                let global_script = backend.profiles.script(None)?;
                let network_settings = current_network_settings_summary(backend)?;
                let undo_history_count = backend.mcp.snapshot().undo_history_count;
                Ok(McpGlobalLayersOutput {
                    merge_yaml,
                    merge_rule_count,
                    global_script_enabled: global_script.active.is_some(),
                    global_script_active: global_script
                        .active
                        .map(|src| backend.redact_log_text(&src)),
                    global_script_draft: backend.redact_log_text(&global_script.draft),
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
                let raw_merged = serde_yaml::to_string(&effective)
                    .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
                let limit = clamp_yaml_max_chars(max_chars);
                let sensitive = backend.sensitive_values();
                let sensitive_refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let (merged_yaml, yaml_truncated, total_yaml_chars, top_level_keys) =
                    crate::config::redact_yaml_str(
                        &raw_merged,
                        &backend.config.secret,
                        &sensitive_refs,
                        section.as_deref(),
                        limit,
                    )?;
                let (mihomo_valid, mihomo_validation_error) =
                    match backend.validate_compiled_offline(&effective) {
                        Ok(()) => (true, None),
                        Err(err) => (false, Some(backend.redact_log_text(&err.message))),
                    };
                Ok(McpMergedProfilePreviewOutput {
                    profile_id: profile.id.as_str().to_owned(),
                    profile_name: profile.name,
                    source_kind: profile_source_kind(&profile.source).into(),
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
                    .map_err(|err| {
                        AppError::new(err.code, backend.redact_log_text(&err.message))
                    })?;
                let after_value = crate::config::redact_yaml_value(
                    &crate::config::parse_yaml_mapping(&preview.yaml)?,
                );
                let mihomo_candidate =
                    crate::config::sanitize_redacted_value_for_mihomo_check(&after_value);
                let (mihomo_valid, mihomo_validation_error) =
                    match backend.validate_compiled_offline(&mihomo_candidate) {
                        Ok(()) => (true, None),
                        Err(err) => (false, Some(backend.redact_log_text(&err.message))),
                    };
                let sensitive = backend.sensitive_values();
                let sensitive_refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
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
                let console_logs = preview
                    .logs
                    .into_iter()
                    .map(|line| backend.redact_log_text(&line))
                    .collect();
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
                let source_kind = profile_source_kind(&profile.source).to_owned();
                if matches!(profile.source, ProfileSource::Remote { .. }) && !allow_remote_overwrite
                {
                    return Ok(McpUpdateProfileYamlOutput {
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
                    });
                }
                let previous_yaml = backend.profiles.yaml(&profile.id)?;
                let resolved_yaml =
                    crate::config::restore_and_validate_profile_yaml(Some(&previous_yaml), &yaml)?;
                let compiled = backend
                    .profiles
                    .validate_agent_profile_yaml_write(&profile.id, &resolved_yaml)?;
                backend.validate_compiled_offline(&compiled)?;
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let is_active = backend.profiles.selected() == Some(&profile.id);
                let reloaded = is_active && backend.engine.is_some();
                let res = execute_profile_write_via_pipeline(
                    backend,
                    AppCommand::UpdateProfileYaml {
                        id: profile.id.clone(),
                        yaml: resolved_yaml,
                    },
                )?;
                backend.refresh_sensitive_values();
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                let after_fingerprint =
                    compute_profile_yaml_fingerprint(backend, &profile.id)?.unwrap_or_default();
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
                let impact_warning =
                    matches!(profile.source, ProfileSource::Remote { .. }).then(|| {
                        "已直接覆写远程订阅 YAML；下次远程订阅刷新时可能会覆盖此次修改。".into()
                    });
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
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::SetProfileScript {
            auth,
            profile_id,
            script,
            enabled,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                if enabled && script.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "script must not be empty when enabled is true",
                    ));
                }
                let profile =
                    resolve_profile_target(backend, Some(profile_id.as_str()), None, false)?;
                let previous_script = backend.profiles.script(Some(&profile.id))?;
                let validated = backend.profiles.validate_agent_script_write(
                    Some(&profile.id),
                    &script,
                    enabled,
                )?;
                for (_, _, after_value) in &validated {
                    backend.validate_compiled_offline(after_value)?;
                }
                let (_, before_value, after_value) = validated
                    .into_iter()
                    .next()
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                let sensitive = backend.sensitive_values();
                let sensitive_refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let diff = compute_script_diff_summary(
                    &crate::config::redact_yaml_value(&before_value),
                    &crate::config::redact_yaml_value(&after_value),
                    &backend.config.secret,
                    &sensitive_refs,
                );
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let next_script = crate::script::ProfileScript {
                    draft: if !script.trim().is_empty() {
                        script.clone()
                    } else {
                        previous_script.draft.clone()
                    },
                    active: enabled.then(|| script.clone()),
                };
                backend.apply_profile_script_atomically(Some(&profile.id), next_script)?;
                let reloaded =
                    backend.engine.is_some() && backend.profiles.selected() == Some(&profile.id);
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                let after_fingerprint =
                    compute_profile_script_fingerprint(backend, Some(&profile.id))?
                        .unwrap_or_default();
                let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                    "profile_script",
                    profile.id.as_str(),
                    format!(
                        "{} script for profile '{}'",
                        if enabled { "Enabled" } else { "Disabled" },
                        profile.name
                    ),
                    after_fingerprint,
                    McpUndoPayload::ProfileScript {
                        scope: Some(profile.id.clone()),
                        target_name: profile.name.clone(),
                        previous_script,
                    },
                );
                Ok(McpSetScriptOutput {
                    scope: "profile".into(),
                    profile_id: Some(profile.id.as_str().to_owned()),
                    profile_name: Some(profile.name.clone()),
                    enabled,
                    reloaded,
                    snapshot_id,
                    diff: Some(diff),
                    summary: if enabled {
                        format!("Saved and enabled script for profile '{}'", profile.name)
                    } else {
                        format!("Disabled script for profile '{}'", profile.name)
                    },
                })
            })();
            let _ = reply.send(result);
        }
        DaemonMcpTask::SetGlobalScript {
            auth,
            script,
            enabled,
            reply,
        } => {
            let result = (|| {
                backend.mcp.shared_state().revalidate_write(&auth)?;
                if enabled && script.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "script must not be empty when enabled is true",
                    ));
                }
                if enabled && backend.profiles.list().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Import a profile before enabling a script",
                    ));
                }
                let previous_script = backend.profiles.script(None)?;
                let validated = backend
                    .profiles
                    .validate_agent_script_write(None, &script, enabled)?;
                for (_, _, after_value) in &validated {
                    backend.validate_compiled_offline(after_value)?;
                }
                let preview_id = resolve_global_script_preview_profile(backend, None)
                    .ok()
                    .map(|p| p.id);
                let diff = preview_id.and_then(|pid| {
                    let (_, before_value, after_value) = validated
                        .iter()
                        .find(|(id, _, _)| id == &pid)
                        .or_else(|| validated.first())?;
                    let sensitive = backend.sensitive_values();
                    let sensitive_refs: Vec<&str> = sensitive
                        .iter()
                        .filter(|v| !v.is_empty())
                        .map(String::as_str)
                        .collect();
                    Some(compute_script_diff_summary(
                        &crate::config::redact_yaml_value(before_value),
                        &crate::config::redact_yaml_value(after_value),
                        &backend.config.secret,
                        &sensitive_refs,
                    ))
                });
                backend.mcp.shared_state().revalidate_write(&auth)?;
                let next_script = crate::script::ProfileScript {
                    draft: if !script.trim().is_empty() {
                        script.clone()
                    } else {
                        previous_script.draft.clone()
                    },
                    active: enabled.then(|| script.clone()),
                };
                backend.apply_profile_script_atomically(None, next_script)?;
                let reloaded = backend.engine.is_some() && backend.profiles.selected().is_some();
                tray_state.invalidate();
                broadcast_profiles_list(backend, server);
                let after_fingerprint =
                    compute_profile_script_fingerprint(backend, None)?.unwrap_or_default();
                let snapshot_id = backend.mcp.shared_state().push_undo_snapshot(
                    "global_script",
                    "global",
                    if enabled {
                        "Enabled global profile script"
                    } else {
                        "Disabled global profile script"
                    },
                    after_fingerprint,
                    McpUndoPayload::ProfileScript {
                        scope: None,
                        target_name: "global".into(),
                        previous_script,
                    },
                );
                Ok(McpSetScriptOutput {
                    scope: "global".into(),
                    profile_id: None,
                    profile_name: None,
                    enabled,
                    reloaded,
                    snapshot_id,
                    diff,
                    summary: if enabled {
                        "Saved and enabled global script".into()
                    } else {
                        "Disabled global script".into()
                    },
                })
            })();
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
                    source_kind: profile_source_kind(&previous.source).into(),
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
                let source_kind = profile_source_kind(&profile.source).to_owned();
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
            let _ = reply.send(result);
        }
        DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id,
            reply,
        } => {
            let result = handle_revert_last_change(backend, server, tray_state, &auth, snapshot_id);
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

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn clamp_yaml_max_chars(requested: Option<usize>) -> usize {
    requested
        .unwrap_or(DEFAULT_PROFILE_YAML_MAX_CHARS)
        .clamp(MIN_PROFILE_YAML_MAX_CHARS, MAX_PROFILE_YAML_MAX_CHARS)
}

fn profile_source_kind(source: &ProfileSource) -> &'static str {
    match source {
        ProfileSource::Local => "local",
        ProfileSource::Remote { .. } => "remote",
    }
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

fn resolve_next_update_policy(
    source: &ProfileSource,
    current: &UpdatePolicy,
    auto_update_enabled: Option<bool>,
    update_interval_minutes: Option<u64>,
) -> Result<UpdatePolicy, AppError> {
    if matches!(source, ProfileSource::Local) {
        if auto_update_enabled == Some(true) || update_interval_minutes.is_some() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Local profiles do not support automatic subscription updates",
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
    let core = backend.profiles.network_settings()?;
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
        system_proxy_enabled,
        tun_enabled,
    })
}

fn handle_update_network_settings(
    backend: &mut Backend,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    input: McpUpdateNetworkSettingsInput,
) -> Result<McpUpdateNetworkSettingsOutput, AppError> {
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
    let is_high_impact = !high_impact_reasons.is_empty();
    let impact_warning = is_high_impact.then(|| {
        format!(
            "{}。请先向用户展示改动并确认后再传入 confirmed: true 重新调用。",
            high_impact_reasons.join("；")
        )
    });

    if is_high_impact && !confirmed {
        return Ok(McpUpdateNetworkSettingsOutput {
            applied: false,
            needs_confirmation: true,
            risk: "high".into(),
            impact_warning,
            changes_summary,
            current_settings: current_summary,
            snapshot_id: None,
            summary: "High-impact network setting change requires user confirmation".into(),
        });
    }

    if changes_summary.is_empty() {
        return Ok(McpUpdateNetworkSettingsOutput {
            applied: true,
            needs_confirmation: false,
            risk: "low".into(),
            impact_warning: None,
            changes_summary,
            current_settings: current_summary,
            snapshot_id: None,
            summary: "No network settings changed".into(),
        });
    }

    apply_network_settings_transactional(backend, &next_core, next_system_proxy, next_tun)?;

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
    tray_state.invalidate();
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
}

fn handle_revert_last_change(
    backend: &mut Backend,
    server: &Arc<crate::ipc::IpcServer>,
    tray_state: &mut tray::TrayState,
    auth: &AuthContext,
    snapshot_id: Option<String>,
) -> Result<McpRevertChangeOutput, AppError> {
    backend.mcp.shared_state().revalidate_write(auth)?;
    let entry = backend
        .mcp
        .shared_state()
        .get_undo_snapshot(snapshot_id.as_deref())
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                match snapshot_id {
                    Some(id) => format!("Undo snapshot '{id}' not found or already evicted"),
                    None => "No AI change snapshots available to revert".into(),
                },
            )
        })?;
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
            previous_script,
        } => {
            backend.apply_profile_script_atomically(scope.as_ref(), previous_script.clone())?;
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
        } => {
            execute_profile_write_via_pipeline(
                backend,
                AppCommand::UpdateMergeConfig {
                    yaml: previous_merge_yaml.clone(),
                },
            )?;
            "Reverted global merge configuration".into()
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
    };

    let remaining_snapshots = backend.mcp.shared_state().remove_undo_snapshot(&entry.id);
    tray_state.invalidate();
    broadcast_profiles_list(backend, server);
    Ok(McpRevertChangeOutput {
        reverted: true,
        snapshot_id: entry.id,
        change_kind: entry.change_kind,
        target: entry.target,
        remaining_snapshots,
        summary,
    })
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
        && let Err(err) = backend.execute_system_proxy(SystemProxyCommand::SetEnabled {
            enabled: target_system_proxy,
        })
    {
        if core_changed {
            let _ = backend.update_core_network(before_core);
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
        if let Err(err) = backend.set_tun_network(&rt_net) {
            if system_proxy_changed {
                let _ = backend.execute_system_proxy(SystemProxyCommand::SetEnabled {
                    enabled: before_system_proxy,
                });
            }
            if core_changed {
                let _ = backend.update_core_network(before_core);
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
    let script = backend.profiles.script(Some(id))?;
    sha256_json(
        "create_local_profile:v1",
        &(
            id.as_str(),
            instance_meta,
            &profile.name,
            &profile.source,
            yaml,
            &script.active,
            &script.draft,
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
    let script = backend.profiles.script(scope)?;
    sha256_json(
        "profile_script:v1",
        &(scope_meta, &script.active, &script.draft),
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
    sha256_json("merge_config:v1", &merge_yaml)
}

fn compute_network_settings_fingerprint(backend: &mut Backend) -> Result<String, AppError> {
    let core = backend.profiles.network_settings()?;
    let summary = current_network_settings_summary(backend)?;
    sha256_json(
        "network_settings:v1",
        &(&core, summary.system_proxy_enabled, summary.tun_enabled),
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
        McpUndoPayload::NetworkSettings { .. } => {
            compute_network_settings_fingerprint(backend).map(Some)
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
