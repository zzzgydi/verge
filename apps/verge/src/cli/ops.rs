use std::time::Duration;

use serde::Serialize;

use crate::domain::{
    AppCommand, AppCommandOutput, AppError, Connection, DomainDnsExplanation, EffectiveDnsSnapshot,
    ErrorCode, HelperStatus, LogEvent, MergePreviewDiff, NetworkSettings, ProfileId, ProxySnapshot,
    RuleEntry, RuleExplanation, RunMode, RuntimeCommand, RuntimeCommandOutput, RuntimeConfigAudit,
    SystemProxyState, explain_dns_for_domain, explain_rule, parse_pin_rule_spec,
};
use crate::optimization::{FailoverEvent, FailoverPolicy, LocalSummary, Report};

use super::client::DaemonClient;

pub const DEFAULT_DELAY_URL: &str = "https://www.gstatic.com/generate_204";
pub const DEFAULT_DELAY_TIMEOUT_MS: u32 = 5_000;
pub const MAX_DELAY_TIMEOUT_MS: u32 = 30_000;
pub const MIN_DELAY_TIMEOUT_MS: u32 = 100;
pub const DEFAULT_CONNECTIONS_LIMIT: usize = 50;
pub const MAX_CONNECTIONS_LIMIT: usize = 500;
pub const DEFAULT_RULES_LIMIT: usize = 100;
pub const MAX_RULES_LIMIT: usize = 2_000;
pub const DEFAULT_LOGS_LIMIT: usize = 50;

#[derive(Clone, Debug, Serialize)]
pub struct ActiveProfileSummary {
    pub id: ProfileId,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StatusOutput {
    pub core_running: bool,
    pub core_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_error: Option<String>,
    pub mode: Option<RunMode>,
    pub network: Option<NetworkSettings>,
    pub system_proxy: Option<SystemProxyState>,
    pub helper: Option<HelperStatus>,
    pub active_profile: Option<ActiveProfileSummary>,
    pub profile_count: usize,
    pub data_directory: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProxiesOutput {
    pub groups: Vec<ProxyGroupSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProxyGroupSummary {
    pub name: String,
    pub kind: String,
    pub selected: Option<String>,
    pub member_count: usize,
    pub members: Vec<ProxyNodeSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProxyNodeSummary {
    pub name: String,
    pub kind: String,
    pub delay_ms: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConnectionsOutput {
    pub upload_total: u64,
    pub download_total: u64,
    pub total_connections: usize,
    pub matched_connections: usize,
    pub connections: Vec<Connection>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RulesOutput {
    pub total_rules: usize,
    pub matched_rules: usize,
    pub rules: Vec<RuleEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogsOutput {
    pub count: usize,
    pub logs: Vec<LogEvent>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DoctorOutput {
    pub core_running: bool,
    pub core_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_error: Option<String>,
    pub mode: Option<RunMode>,
    pub network: Option<NetworkSettings>,
    pub system_proxy_enabled: Option<bool>,
    pub helper: Option<HelperStatus>,
    pub active_profile: Option<ActiveProfileSummary>,
    pub observe_enabled: bool,
    pub active_probes_enabled: bool,
    pub failover_policy: FailoverPolicy,
    pub recent_failover_events: Vec<FailoverEvent>,
    pub latest_report: Option<Report>,
    pub local_summary: Option<LocalSummary>,
    pub static_config_audit: Option<RuntimeConfigAudit>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExplainDnsOutput {
    pub snapshot: EffectiveDnsSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explanation: Option<DomainDnsExplanation>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DelayTestOutput {
    pub proxy: String,
    pub url: String,
    pub timeout_ms: u32,
    pub delay_ms: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModeOutput {
    pub mode: RunMode,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectOutput {
    pub group: String,
    pub proxy: String,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct AddRuleOutput {
    pub rule: String,
    pub dry_run: bool,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_merge_yaml: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_profile_id: Option<ProfileId>,
}

pub type MergePreviewOutput = MergePreviewDiff;

#[derive(Clone, Debug, Serialize)]
pub struct MergeApplyOutput {
    pub applied: bool,
    pub summary: String,
}

pub fn run_status(client: &mut DaemonClient) -> Result<StatusOutput, AppError> {
    let (profiles, selected) = list_profiles(client)?;
    let active_profile = selected.as_ref().and_then(|id| {
        profiles
            .iter()
            .find(|p| &p.id == id)
            .map(|p| ActiveProfileSummary {
                id: p.id.clone(),
                name: p.name.clone(),
            })
    });
    let offline = |code| {
        matches!(
            code,
            ErrorCode::CoreUnavailable
                | ErrorCode::CoreRejectedConfig
                | ErrorCode::ConfigValidationAborted
                | ErrorCode::ConfigValidationTimeout
                | ErrorCode::Conflict
        )
    };
    let mut core_error: Option<String> = None;
    let core_version = match client.try_runtime_read(RuntimeCommand::GetVersion)? {
        Ok(res) => match res.output {
            RuntimeCommandOutput::Version(v) => Some(v),
            _ => None,
        },
        Err(err) if offline(err.code) => {
            core_error = Some(err.message);
            None
        }
        Err(err) => return Err(err),
    };
    let mode = match client.try_runtime_read(RuntimeCommand::GetMode)? {
        Ok(res) => match res.output {
            RuntimeCommandOutput::Mode(m) => Some(m),
            _ => None,
        },
        Err(err) if offline(err.code) => {
            if core_error.is_none() {
                core_error = Some(err.message);
            }
            None
        }
        Err(err) => return Err(err),
    };
    let network = match client.try_runtime_read(RuntimeCommand::GetNetworkSettings)? {
        Ok(res) => match res.output {
            RuntimeCommandOutput::NetworkSettings(n) => Some(n),
            _ => None,
        },
        Err(err) if offline(err.code) => {
            if core_error.is_none() {
                core_error = Some(err.message);
            }
            None
        }
        Err(err) => return Err(err),
    };
    let system_proxy = client.system_proxy_state().ok().map(|res| res.state);
    let helper = match client.profile_read(AppCommand::GetHelperStatus) {
        Ok(res) => match res.output {
            AppCommandOutput::HelperStatus(status) => Some(status),
            _ => None,
        },
        Err(_) => None,
    };
    let data_directory = client.initial().application_settings.data_directory.clone();
    Ok(StatusOutput {
        core_running: core_version.is_some() || mode.is_some(),
        core_version,
        core_error,
        mode,
        network,
        system_proxy,
        helper,
        active_profile,
        profile_count: profiles.len(),
        data_directory,
    })
}

pub fn run_proxies(client: &mut DaemonClient) -> Result<ProxiesOutput, AppError> {
    Ok(format_proxies_output(proxy_snapshot(client)?))
}

fn proxy_snapshot(client: &mut DaemonClient) -> Result<ProxySnapshot, AppError> {
    let result = client.runtime_read(RuntimeCommand::ListProxyGroups)?;
    let RuntimeCommandOutput::ProxyGroups(snapshot) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for proxy groups",
        ));
    };
    Ok(snapshot)
}

fn format_proxies_output(snapshot: ProxySnapshot) -> ProxiesOutput {
    let groups = snapshot
        .groups
        .into_iter()
        .map(|group| {
            let members = group
                .members
                .into_iter()
                .map(|member_name| {
                    let details = snapshot.proxies.get(&member_name);
                    ProxyNodeSummary {
                        name: member_name,
                        kind: details
                            .map(|d| d.kind.clone())
                            .unwrap_or_else(|| "Unknown".into()),
                        delay_ms: details.and_then(|d| d.delay),
                    }
                })
                .collect::<Vec<_>>();
            ProxyGroupSummary {
                name: group.name,
                kind: group.kind,
                selected: group.selected,
                member_count: members.len(),
                members,
            }
        })
        .collect();
    ProxiesOutput { groups }
}

pub fn run_connections(
    client: &mut DaemonClient,
    host: Option<&str>,
    chain: Option<&str>,
    limit: usize,
) -> Result<ConnectionsOutput, AppError> {
    if limit == 0 || limit > MAX_CONNECTIONS_LIMIT {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("connections limit must be between 1 and {MAX_CONNECTIONS_LIMIT}"),
        ));
    }
    let result = client.runtime_read(RuntimeCommand::ListConnections)?;
    let RuntimeCommandOutput::Connections(snapshot) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for connections",
        ));
    };
    let host_filter = host
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    let chain_filter = chain
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    let total_connections = snapshot.connection_count.max(snapshot.connections.len());
    let filtered: Vec<Connection> = snapshot
        .connections
        .into_iter()
        .filter(|conn| {
            if let Some(ref host_q) = host_filter {
                let host_matches = conn.host.to_ascii_lowercase().contains(host_q)
                    || conn.destination.to_ascii_lowercase().contains(host_q);
                if !host_matches {
                    return false;
                }
            }
            if let Some(ref chain_q) = chain_filter {
                let chain_matches = conn
                    .chains
                    .iter()
                    .any(|item| item.to_ascii_lowercase().contains(chain_q));
                if !chain_matches {
                    return false;
                }
            }
            true
        })
        .collect();
    let matched_connections = filtered.len();
    let connections = filtered.into_iter().take(limit).collect();
    Ok(ConnectionsOutput {
        upload_total: snapshot.upload_total,
        download_total: snapshot.download_total,
        total_connections,
        matched_connections,
        connections,
    })
}

pub fn run_rules(
    client: &mut DaemonClient,
    query: Option<&str>,
    limit: usize,
) -> Result<RulesOutput, AppError> {
    if limit == 0 || limit > MAX_RULES_LIMIT {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("rules limit must be between 1 and {MAX_RULES_LIMIT}"),
        ));
    }
    let rules = fetch_rules(client)?;
    let total_rules = rules.len();
    let query_lower = query
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    let filtered: Vec<RuleEntry> = rules
        .into_iter()
        .filter(|entry| {
            let Some(ref q) = query_lower else {
                return true;
            };
            entry.kind.to_ascii_lowercase().contains(q)
                || entry.payload.to_ascii_lowercase().contains(q)
                || entry.proxy.to_ascii_lowercase().contains(q)
        })
        .collect();
    let matched_rules = filtered.len();
    let rules = filtered.into_iter().take(limit).collect();
    Ok(RulesOutput {
        total_rules,
        matched_rules,
        rules,
    })
}

pub fn run_logs(
    client: &mut DaemonClient,
    level: Option<String>,
    limit: usize,
) -> Result<LogsOutput, AppError> {
    let result = client.profile_read(AppCommand::GetRecentLogs { level, limit })?;
    let AppCommandOutput::RecentLogs(logs) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for logs",
        ));
    };
    Ok(LogsOutput {
        count: logs.len(),
        logs,
    })
}

pub fn run_doctor(client: &mut DaemonClient) -> Result<DoctorOutput, AppError> {
    let status = run_status(client)?;
    let optimization = client.optimization_state()?;
    let system_proxy_enabled = status
        .system_proxy
        .as_ref()
        .map(SystemProxyState::unified_enabled);
    let static_config_audit = match client.profile_read(AppCommand::AuditRuntimeConfig) {
        Ok(res) => match res.output {
            AppCommandOutput::RuntimeConfigAudit(audit) => audit,
            _ => None,
        },
        Err(_) => None,
    };
    let local_summary = optimization
        .report
        .as_ref()
        .and_then(crate::optimization::summarize_local);

    Ok(DoctorOutput {
        core_running: status.core_running,
        core_version: status.core_version,
        core_error: status.core_error,
        mode: status.mode,
        network: status.network,
        system_proxy_enabled,
        helper: status.helper,
        active_profile: status.active_profile,
        observe_enabled: optimization.observe,
        active_probes_enabled: optimization.active_probes,
        failover_policy: optimization.failover_policy,
        recent_failover_events: optimization.failover_history,
        latest_report: optimization.report,
        local_summary,
        static_config_audit,
        last_error: optimization.error,
    })
}

pub fn run_delay_test(
    client: &mut DaemonClient,
    proxy: &str,
    url: Option<&str>,
    timeout_ms: Option<u32>,
) -> Result<DelayTestOutput, AppError> {
    let proxy = proxy.trim();
    if proxy.is_empty() || proxy.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "proxy node name must be non-empty",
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
    let io_timeout = Duration::from_millis(u64::from(timeout_ms).saturating_add(5_000))
        .max(Duration::from_secs(15));
    let provider = proxy_snapshot(client)?
        .delay_provider(proxy)?
        .map(str::to_owned);
    let result = client.runtime_write(
        RuntimeCommand::TestProxyDelay {
            provider,
            proxy: proxy.to_owned(),
            url: url.to_owned(),
            timeout_ms,
        },
        Some(io_timeout),
    )?;
    let RuntimeCommandOutput::Delay(delay_ms) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for delay test",
        ));
    };
    Ok(DelayTestOutput {
        proxy: proxy.to_owned(),
        url: url.to_owned(),
        timeout_ms,
        delay_ms,
    })
}

pub fn run_explain_rule(
    client: &mut DaemonClient,
    target: &str,
) -> Result<RuleExplanation, AppError> {
    crate::domain::parse_explain_target(target)?;
    let rules = fetch_rules(client)?;
    explain_rule(&rules, target)
}

pub fn run_explain_dns(
    client: &mut DaemonClient,
    target: Option<&str>,
) -> Result<ExplainDnsOutput, AppError> {
    if let Some(target) = target {
        crate::domain::parse_explain_target(target)?;
    }
    if !client
        .initial()
        .capabilities
        .iter()
        .any(|cap| cap == crate::ipc::protocol::DNS_INSPECT_V1)
    {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "running Verge daemon does not support effective DNS inspection (missing dns_inspect_v1 capability); restart the daemon to upgrade",
        ));
    }
    let result = client.profile_read(AppCommand::InspectEffectiveDns)?;
    let AppCommandOutput::EffectiveDns(snapshot) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for effective DNS inspection",
        ));
    };
    let snapshot = *snapshot;
    let explanation = target
        .map(|domain| explain_dns_for_domain(&snapshot, domain))
        .transpose()?;
    Ok(ExplainDnsOutput {
        snapshot,
        explanation,
    })
}

pub fn run_set_mode(client: &mut DaemonClient, mode: RunMode) -> Result<ModeOutput, AppError> {
    let result = client.runtime_write(RuntimeCommand::SetMode { mode }, None)?;
    Ok(ModeOutput {
        mode,
        summary: result.summary,
    })
}

pub fn run_select_proxy(
    client: &mut DaemonClient,
    group: &str,
    proxy: &str,
) -> Result<SelectOutput, AppError> {
    let group = group.trim();
    let proxy = proxy.trim();
    if group.is_empty() || proxy.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "both group and proxy node names must be non-empty",
        ));
    }
    let result = client.runtime_write(
        RuntimeCommand::SelectProxy {
            group: group.to_owned(),
            proxy: proxy.to_owned(),
        },
        None,
    )?;
    Ok(SelectOutput {
        group: group.to_owned(),
        proxy: proxy.to_owned(),
        summary: result.summary,
    })
}

pub fn run_add_rule(
    client: &mut DaemonClient,
    spec: &str,
    dry_run: bool,
) -> Result<AddRuleOutput, AppError> {
    let request = parse_pin_rule_spec(spec)?;
    let built_rule = request.build_rule()?;
    if dry_run {
        let result = client.profile_read(AppCommand::PreviewPinConnectionRule { request })?;
        return match result.output {
            AppCommandOutput::PinRulePreview {
                rule,
                next_merge_yaml,
                profile_id,
            } => Ok(AddRuleOutput {
                rule,
                dry_run: true,
                summary: result.summary,
                next_merge_yaml: Some(next_merge_yaml),
                preview_profile_id: profile_id,
            }),
            _ => Err(AppError::new(
                ErrorCode::PlatformFailed,
                "daemon returned unexpected output for pin-rule dry run",
            )),
        };
    }
    let result = client.profile_write(AppCommand::PinConnectionRule { request })?;
    let rule = match result.output {
        AppCommandOutput::PinnedRule { rule, .. } => rule,
        _ => built_rule,
    };
    Ok(AddRuleOutput {
        rule,
        dry_run: false,
        summary: result.summary,
        next_merge_yaml: None,
        preview_profile_id: None,
    })
}

pub fn run_merge_preview(
    client: &mut DaemonClient,
    yaml: &str,
) -> Result<MergePreviewOutput, AppError> {
    crate::config::parse_merge_yaml(yaml)?;
    let (_, selected) = list_profiles(client)?;
    let profile_id = selected.ok_or_else(|| {
        AppError::new(
            ErrorCode::Conflict,
            "no active profile is selected; select a profile before previewing merge YAML",
        )
    })?;
    let result = client.profile_read(AppCommand::PreviewMergeDiff {
        id: profile_id,
        yaml: yaml.to_owned(),
    })?;
    let AppCommandOutput::MergePreviewDiff(diff) = result.output else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for merge preview",
        ));
    };
    Ok(diff)
}

pub fn run_merge_apply(
    client: &mut DaemonClient,
    yaml: &str,
) -> Result<MergeApplyOutput, AppError> {
    crate::config::parse_merge_yaml(yaml)?;
    let result = client.profile_write(AppCommand::UpdateMergeConfig {
        yaml: yaml.to_owned(),
    })?;
    Ok(MergeApplyOutput {
        applied: true,
        summary: result.summary,
    })
}

pub fn parse_run_mode(value: &str) -> Result<RunMode, AppError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "rule" => Ok(RunMode::Rule),
        "global" => Ok(RunMode::Global),
        "direct" => Ok(RunMode::Direct),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid mode '{other}'; expected rule, global, or direct"),
        )),
    }
}

fn list_profiles(
    client: &mut DaemonClient,
) -> Result<(Vec<crate::domain::Profile>, Option<ProfileId>), AppError> {
    let result = client.profile_read(AppCommand::ListProfiles)?;
    match result.output {
        AppCommandOutput::Profiles { profiles, selected } => Ok((profiles, selected)),
        _ => Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for profiles",
        )),
    }
}

fn fetch_rules(client: &mut DaemonClient) -> Result<Vec<RuleEntry>, AppError> {
    let result = client.runtime_read(RuntimeCommand::ListRules)?;
    match result.output {
        RuntimeCommandOutput::Rules(rules) => Ok(rules),
        _ => Err(AppError::new(
            ErrorCode::PlatformFailed,
            "daemon returned unexpected output for rules",
        )),
    }
}
