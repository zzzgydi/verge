pub mod client;
pub mod ops;

use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
};

use serde::Serialize;

use crate::domain::{AppError, ErrorCode, RunMode};

use client::{DaemonClient, resolve_socket_path};
use ops::{
    AddRuleOutput, ConnectionsOutput, DEFAULT_CONNECTIONS_LIMIT, DEFAULT_LOGS_LIMIT,
    DEFAULT_RULES_LIMIT, DelayTestOutput, DoctorOutput, ExplainDnsOutput, LogsOutput,
    MergeApplyOutput, MergePreviewOutput, ModeOutput, ProxiesOutput, RulesOutput, SelectOutput,
    StatusOutput, parse_run_mode,
};

const MAX_MERGE_INPUT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CliInvocation {
    pub json: bool,
    pub socket: Option<PathBuf>,
    pub command: CliCommand,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MergeInput {
    Inline(String),
    File(PathBuf),
    Stdin,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CliCommand {
    Help,
    Status,
    Proxies,
    Connections {
        host: Option<String>,
        chain: Option<String>,
        limit: usize,
    },
    Rules {
        query: Option<String>,
        limit: usize,
    },
    Logs {
        level: Option<String>,
        limit: usize,
    },
    Doctor,
    DelayTest {
        proxy: String,
        url: Option<String>,
        timeout_ms: Option<u32>,
    },
    ExplainRule {
        target: String,
    },
    ExplainDns {
        target: Option<String>,
    },
    Mode {
        mode: RunMode,
    },
    Select {
        group: String,
        proxy: String,
    },
    AddRule {
        rule: String,
        dry_run: bool,
    },
    MergePreview {
        input: MergeInput,
    },
    MergeApply {
        input: MergeInput,
    },
}

pub fn run_main(args: &[String]) -> i32 {
    let invocation = match parse_cli_args(args) {
        Ok(invocation) => invocation,
        Err(error) => {
            let wants_json = args.iter().any(|arg| arg == "--json");
            write_error(io::stderr(), &error, wants_json);
            return 2;
        }
    };
    if invocation.command == CliCommand::Help {
        let _ = write!(io::stdout(), "{}", cli_help_text());
        return 0;
    }
    match execute_invocation(&invocation, io::stdout()) {
        Ok(()) => 0,
        Err(error) => {
            write_error(io::stderr(), &error, invocation.json);
            1
        }
    }
}

pub fn execute_invocation(invocation: &CliInvocation, mut out: impl Write) -> Result<(), AppError> {
    let socket_path = resolve_socket_path(invocation.socket.as_deref())?;
    let mut client = DaemonClient::connect(&socket_path)?;
    match &invocation.command {
        CliCommand::Help => {
            write!(out, "{}", cli_help_text()).map_err(io_err)?;
        }
        CliCommand::Status => {
            let output = ops::run_status(&mut client)?;
            render_output(&mut out, invocation.json, &output, format_status)?;
        }
        CliCommand::Proxies => {
            let output = ops::run_proxies(&mut client)?;
            render_output(&mut out, invocation.json, &output, format_proxies)?;
        }
        CliCommand::Connections { host, chain, limit } => {
            let output =
                ops::run_connections(&mut client, host.as_deref(), chain.as_deref(), *limit)?;
            render_output(&mut out, invocation.json, &output, format_connections)?;
        }
        CliCommand::Rules { query, limit } => {
            let output = ops::run_rules(&mut client, query.as_deref(), *limit)?;
            render_output(&mut out, invocation.json, &output, format_rules)?;
        }
        CliCommand::Logs { level, limit } => {
            let output = ops::run_logs(&mut client, level.clone(), *limit)?;
            render_output(&mut out, invocation.json, &output, format_logs)?;
        }
        CliCommand::Doctor => {
            let output = ops::run_doctor(&mut client)?;
            render_output(&mut out, invocation.json, &output, format_doctor)?;
        }
        CliCommand::DelayTest {
            proxy,
            url,
            timeout_ms,
        } => {
            let output = ops::run_delay_test(&mut client, proxy, url.as_deref(), *timeout_ms)?;
            render_output(&mut out, invocation.json, &output, format_delay_test)?;
        }
        CliCommand::ExplainRule { target } => {
            let output = ops::run_explain_rule(&mut client, target)?;
            render_output(&mut out, invocation.json, &output, format_explain_rule)?;
        }
        CliCommand::ExplainDns { target } => {
            let output = ops::run_explain_dns(&mut client, target.as_deref())?;
            render_output(&mut out, invocation.json, &output, format_explain_dns)?;
        }
        CliCommand::Mode { mode } => {
            let output = ops::run_set_mode(&mut client, *mode)?;
            render_output(&mut out, invocation.json, &output, format_mode)?;
        }
        CliCommand::Select { group, proxy } => {
            let output = ops::run_select_proxy(&mut client, group, proxy)?;
            render_output(&mut out, invocation.json, &output, format_select)?;
        }
        CliCommand::AddRule { rule, dry_run } => {
            let output = ops::run_add_rule(&mut client, rule, *dry_run)?;
            render_output(&mut out, invocation.json, &output, format_add_rule)?;
        }
        CliCommand::MergePreview { input } => {
            let yaml = read_merge_input(input)?;
            let output = ops::run_merge_preview(&mut client, &yaml)?;
            render_output(&mut out, invocation.json, &output, format_merge_preview)?;
        }
        CliCommand::MergeApply { input } => {
            let yaml = read_merge_input(input)?;
            let output = ops::run_merge_apply(&mut client, &yaml)?;
            render_output(&mut out, invocation.json, &output, format_merge_apply)?;
        }
    }
    Ok(())
}

pub fn parse_cli_args(args: &[String]) -> Result<CliInvocation, AppError> {
    let mut json = false;
    let mut socket: Option<PathBuf> = None;
    let mut rest: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--json" => {
                json = true;
                i += 1;
            }
            "--socket" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    AppError::new(ErrorCode::InvalidInput, "--socket requires a file path")
                })?;
                socket = Some(PathBuf::from(value));
                i += 2;
            }
            other if other.starts_with("--socket=") => {
                let value = other.trim_start_matches("--socket=");
                if value.is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "--socket requires a non-empty file path",
                    ));
                }
                socket = Some(PathBuf::from(value));
                i += 1;
            }
            "-h" | "--help" => {
                return Ok(CliInvocation {
                    json,
                    socket,
                    command: CliCommand::Help,
                });
            }
            _ => {
                rest.push(args[i].clone());
                i += 1;
            }
        }
    }

    if rest.is_empty() {
        return Ok(CliInvocation {
            json,
            socket,
            command: CliCommand::Help,
        });
    }

    let sub = rest[0].as_str();
    let tail = &rest[1..];
    let command = match sub {
        "help" => CliCommand::Help,
        "status" => {
            reject_extra_args("status", tail)?;
            CliCommand::Status
        }
        "proxies" => {
            reject_extra_args("proxies", tail)?;
            CliCommand::Proxies
        }
        "connections" => parse_connections_args(tail)?,
        "rules" => parse_rules_args(tail)?,
        "logs" => parse_logs_args(tail)?,
        "doctor" => {
            reject_extra_args("doctor", tail)?;
            CliCommand::Doctor
        }
        "delay-test" => parse_delay_test_args(tail)?,
        "explain-rule" => {
            if tail.len() != 1 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "usage: verge-gpui cli explain-rule <domain|url|ip>",
                ));
            }
            CliCommand::ExplainRule {
                target: tail[0].clone(),
            }
        }
        "explain-dns" => {
            if tail.len() > 1 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "usage: verge-gpui cli explain-dns [domain|url|ip]",
                ));
            }
            CliCommand::ExplainDns {
                target: tail.first().cloned(),
            }
        }
        "mode" => {
            if tail.len() != 1 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "usage: verge-gpui cli mode <rule|global|direct>",
                ));
            }
            CliCommand::Mode {
                mode: parse_run_mode(&tail[0])?,
            }
        }
        "select" => {
            if tail.len() != 2 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "usage: verge-gpui cli select <group> <node>",
                ));
            }
            CliCommand::Select {
                group: tail[0].clone(),
                proxy: tail[1].clone(),
            }
        }
        "add-rule" => parse_add_rule_args(tail)?,
        "merge" => parse_merge_args(tail)?,
        other => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("unknown cli subcommand '{other}'; run 'verge-gpui cli --help'"),
            ));
        }
    };

    Ok(CliInvocation {
        json,
        socket,
        command,
    })
}

fn reject_extra_args(cmd: &str, args: &[String]) -> Result<(), AppError> {
    if !args.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unexpected argument '{}' for '{cmd}'", args[0]),
        ));
    }
    Ok(())
}

fn parse_connections_args(args: &[String]) -> Result<CliCommand, AppError> {
    let mut host = None;
    let mut chain = None;
    let mut limit = DEFAULT_CONNECTIONS_LIMIT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" => {
                host = Some(next_value(args, i, "--host")?);
                i += 2;
            }
            "--chain" => {
                chain = Some(next_value(args, i, "--chain")?);
                i += 2;
            }
            "--limit" => {
                let raw = next_value(args, i, "--limit")?;
                limit = raw.parse::<usize>().map_err(|_| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "--limit must be a positive integer",
                    )
                })?;
                i += 2;
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected option '{other}' for 'connections'"),
                ));
            }
        }
    }
    Ok(CliCommand::Connections { host, chain, limit })
}

fn parse_rules_args(args: &[String]) -> Result<CliCommand, AppError> {
    let mut query = None;
    let mut limit = DEFAULT_RULES_LIMIT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--query" => {
                query = Some(next_value(args, i, "--query")?);
                i += 2;
            }
            "--limit" => {
                let raw = next_value(args, i, "--limit")?;
                limit = raw.parse::<usize>().map_err(|_| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "--limit must be a positive integer",
                    )
                })?;
                i += 2;
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected option '{other}' for 'rules'"),
                ));
            }
        }
    }
    Ok(CliCommand::Rules { query, limit })
}

fn parse_logs_args(args: &[String]) -> Result<CliCommand, AppError> {
    let mut level = None;
    let mut limit = DEFAULT_LOGS_LIMIT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--level" => {
                level = Some(next_value(args, i, "--level")?);
                i += 2;
            }
            "--limit" => {
                let raw = next_value(args, i, "--limit")?;
                limit = raw.parse::<usize>().map_err(|_| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "--limit must be a positive integer",
                    )
                })?;
                i += 2;
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected option '{other}' for 'logs'"),
                ));
            }
        }
    }
    Ok(CliCommand::Logs { level, limit })
}

fn parse_delay_test_args(args: &[String]) -> Result<CliCommand, AppError> {
    let mut proxy = None;
    let mut url = None;
    let mut timeout_ms = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" => {
                url = Some(next_value(args, i, "--url")?);
                i += 2;
            }
            "--timeout-ms" => {
                let raw = next_value(args, i, "--timeout-ms")?;
                let parsed = raw.parse::<u32>().map_err(|_| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        "--timeout-ms must be a positive integer",
                    )
                })?;
                timeout_ms = Some(parsed);
                i += 2;
            }
            other if other.starts_with("--") => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected option '{other}' for 'delay-test'"),
                ));
            }
            value => {
                if proxy.is_some() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "delay-test accepts only one <node> argument",
                    ));
                }
                proxy = Some(value.to_owned());
                i += 1;
            }
        }
    }
    let proxy = proxy.ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "usage: verge-gpui cli delay-test <node> [--url <url>] [--timeout-ms <ms>]",
        )
    })?;
    Ok(CliCommand::DelayTest {
        proxy,
        url,
        timeout_ms,
    })
}

fn parse_add_rule_args(args: &[String]) -> Result<CliCommand, AppError> {
    let mut rule = None;
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            other if other.starts_with("--") => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("unexpected option '{other}' for 'add-rule'"),
                ));
            }
            value => {
                if rule.is_some() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "add-rule accepts only one <rule> argument",
                    ));
                }
                rule = Some(value.to_owned());
            }
        }
    }
    let rule = rule.ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "usage: verge-gpui cli add-rule <TYPE,PATTERN,TARGET[,no-resolve]> [--dry-run]",
        )
    })?;
    Ok(CliCommand::AddRule { rule, dry_run })
}

fn parse_merge_args(args: &[String]) -> Result<CliCommand, AppError> {
    let Some(action) = args.first().map(String::as_str) else {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "usage: verge-gpui cli merge <preview|apply> (<yaml> | --file <path> | -)",
        ));
    };
    let tail = &args[1..];
    let input = match tail {
        [flag, path] if flag == "--file" => MergeInput::File(PathBuf::from(path)),
        [single] if single == "-" => MergeInput::Stdin,
        [single] if !single.starts_with("--") => MergeInput::Inline(single.clone()),
        _ => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "usage: verge-gpui cli merge <preview|apply> (<yaml> | --file <path> | -)",
            ));
        }
    };
    match action {
        "preview" => Ok(CliCommand::MergePreview { input }),
        "apply" => Ok(CliCommand::MergeApply { input }),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("unknown merge subcommand '{other}'; expected preview or apply"),
        )),
    }
}

fn next_value(args: &[String], index: usize, flag: &str) -> Result<String, AppError> {
    args.get(index + 1)
        .cloned()
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, format!("{flag} requires a value")))
}

fn read_merge_input(input: &MergeInput) -> Result<String, AppError> {
    match input {
        MergeInput::Inline(yaml) => {
            if yaml.len() > MAX_MERGE_INPUT_BYTES {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "merge YAML exceeds 2 MiB size limit",
                ));
            }
            Ok(yaml.clone())
        }
        MergeInput::File(path) => {
            let meta = fs::metadata(path).map_err(|e| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("failed to read {}: {e}", path.display()),
                )
            })?;
            if meta.len() > MAX_MERGE_INPUT_BYTES as u64 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "merge YAML file exceeds 2 MiB size limit",
                ));
            }
            fs::read_to_string(path).map_err(|e| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("failed to read {}: {e}", path.display()),
                )
            })
        }
        MergeInput::Stdin => {
            let mut buf = Vec::new();
            io::stdin()
                .take((MAX_MERGE_INPUT_BYTES + 1) as u64)
                .read_to_end(&mut buf)
                .map_err(|e| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        format!("failed to read stdin: {e}"),
                    )
                })?;
            if buf.len() > MAX_MERGE_INPUT_BYTES {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "merge YAML from stdin exceeds 2 MiB size limit",
                ));
            }
            String::from_utf8(buf).map_err(|_| {
                AppError::new(ErrorCode::InvalidInput, "merge YAML must be valid UTF-8")
            })
        }
    }
}

fn render_output<T: Serialize>(
    out: &mut impl Write,
    json: bool,
    value: &T,
    human: fn(&T) -> String,
) -> Result<(), AppError> {
    if json {
        let encoded = serde_json::to_string_pretty(value)
            .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
        writeln!(out, "{encoded}").map_err(io_err)?;
    } else {
        write!(out, "{}", human(value)).map_err(io_err)?;
    }
    Ok(())
}

fn write_error(mut err_out: impl Write, error: &AppError, json: bool) {
    if json {
        let payload = serde_json::json!({
            "error": {
                "code": error.code,
                "message": error.message,
            }
        });
        let _ = writeln!(err_out, "{payload}");
    } else {
        let _ = writeln!(err_out, "error ({:?}): {}", error.code, error.message);
    }
}

fn io_err(error: io::Error) -> AppError {
    AppError::new(ErrorCode::PlatformFailed, error.to_string())
}

fn format_status(status: &StatusOutput) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "Core: {}",
        if status.core_running {
            status
                .core_version
                .as_deref()
                .map(|v| format!("running ({v})"))
                .unwrap_or_else(|| "running".into())
        } else {
            "stopped".into()
        }
    ));
    if let Some(ref error) = status.core_error {
        lines.push(format!("Core Error: {error}"));
    }
    if let Some(mode) = status.mode {
        lines.push(format!("Mode: {mode:?}"));
    }
    if let Some(ref net) = status.network {
        lines.push(format!(
            "Network: tun={}, dns={}, ipv6={}",
            net.tun_enabled, net.dns_enabled, net.ipv6_enabled
        ));
    }
    if let Some(ref sp) = status.system_proxy {
        let enabled = sp.unified_enabled();
        lines.push(format!(
            "System Proxy: {}",
            if enabled { "on" } else { "off" }
        ));
    }
    if let Some(ref profile) = status.active_profile {
        lines.push(format!(
            "Profile: {} ({})",
            profile.name,
            profile.id.as_str()
        ));
    } else {
        lines.push("Profile: none".into());
    }
    lines.push(format!("Data Dir: {}", status.data_directory));
    format!("{}\n", lines.join("\n"))
}

fn format_proxies(proxies: &ProxiesOutput) -> String {
    if proxies.groups.is_empty() {
        return "No proxy groups.\n".into();
    }
    let mut out = String::new();
    for group in &proxies.groups {
        out.push_str(&format!(
            "{} [{}] -> {} ({} nodes)\n",
            group.name,
            group.kind,
            group.selected.as_deref().unwrap_or("-"),
            group.member_count
        ));
        for member in &group.members {
            let delay = member
                .delay_ms
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_else(|| "-".into());
            let marker = if group.selected.as_deref() == Some(member.name.as_str()) {
                "*"
            } else {
                " "
            };
            out.push_str(&format!(
                "  {marker} {} ({}, {delay})\n",
                member.name, member.kind
            ));
        }
    }
    out
}

fn format_connections(connections: &ConnectionsOutput) -> String {
    let mut out = format!(
        "Connections: showing {} of {} matched ({} total), up={}B, down={}B\n",
        connections.connections.len(),
        connections.matched_connections,
        connections.total_connections,
        connections.upload_total,
        connections.download_total
    );
    for conn in &connections.connections {
        let host = if conn.host.is_empty() {
            conn.destination.as_str()
        } else {
            conn.host.as_str()
        };
        let chain = conn.chains.join(" -> ");
        out.push_str(&format!(
            "  {} | {} | {} | {} ({})\n",
            host, conn.network, chain, conn.rule, conn.rule_payload
        ));
    }
    out
}

fn format_rules(rules: &RulesOutput) -> String {
    let mut out = format!(
        "Rules: showing {} of {} matched ({} total)\n",
        rules.rules.len(),
        rules.matched_rules,
        rules.total_rules
    );
    for entry in &rules.rules {
        if entry.payload.is_empty() {
            out.push_str(&format!("  {}, {}\n", entry.kind, entry.proxy));
        } else {
            out.push_str(&format!(
                "  {},{},{}\n",
                entry.kind, entry.payload, entry.proxy
            ));
        }
    }
    out
}

fn format_logs(logs: &LogsOutput) -> String {
    if logs.logs.is_empty() {
        return "No recent logs.\n".into();
    }
    let mut out = String::new();
    for entry in &logs.logs {
        out.push_str(&format!("[{}] {}\n", entry.level, entry.payload));
    }
    out
}

fn format_doctor(doctor: &DoctorOutput) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Core: {} ({})\n",
        if doctor.core_running {
            "running"
        } else {
            "stopped"
        },
        doctor.core_version.as_deref().unwrap_or("-")
    ));
    if let Some(ref error) = doctor.core_error {
        out.push_str(&format!("Core Error: {error}\n"));
    }
    if let Some(mode) = doctor.mode {
        out.push_str(&format!("Mode: {mode:?}\n"));
    }
    if let Some(ref audit) = doctor.static_config_audit {
        out.push_str(&format!(
            "Config Audit [{}]: {}\n",
            audit.severity, audit.detail
        ));
    }
    out.push_str(&format!(
        "Failover: enabled={}, threshold={}, cooldown={}s, events={}\n",
        doctor.failover_policy.enabled,
        doctor.failover_policy.failure_threshold,
        doctor.failover_policy.cooldown_secs,
        doctor.recent_failover_events.len()
    ));
    if let Some(ref report) = doctor.latest_report {
        out.push_str(&format!(
            "Latest Doctor Report: {} findings, {} measurements\n",
            report.findings.len(),
            report.measurements.len()
        ));
        for finding in &report.findings {
            out.push_str(&format!(
                "  [{:?}] {}: {}\n",
                finding.severity, finding.code, finding.detail
            ));
        }
    } else {
        out.push_str("Latest Doctor Report: none\n");
    }
    out
}

fn format_delay_test(delay: &DelayTestOutput) -> String {
    format!("{} -> {} ms ({})\n", delay.proxy, delay.delay_ms, delay.url)
}

fn format_explain_rule(explanation: &crate::domain::RuleExplanation) -> String {
    let mut out = format!(
        "Target: {} ({:?})\n",
        explanation.normalized_target, explanation.target_kind
    );
    if explanation.matched {
        out.push_str(&format!(
            "Matched: #{} {},{} -> {}\n",
            explanation.rule_index.unwrap_or(0),
            explanation.rule_kind.as_deref().unwrap_or(""),
            explanation.rule_payload.as_deref().unwrap_or(""),
            explanation.proxy.as_deref().unwrap_or("")
        ));
    } else {
        out.push_str("Matched: none\n");
    }
    if let Some(ref note) = explanation.note {
        out.push_str(&format!("Note: {note}\n"));
    }
    out
}

fn format_dns_source_layer(layer: crate::domain::DnsSourceLayer) -> &'static str {
    use crate::domain::DnsSourceLayer;
    match layer {
        DnsSourceLayer::Profile => "profile",
        DnsSourceLayer::GlobalPipeline => "global-pipeline",
        DnsSourceLayer::ProfilePipeline => "profile-pipeline",
        DnsSourceLayer::GlobalScript => "global-script",
        DnsSourceLayer::ProfileScript => "profile-script",
        DnsSourceLayer::GlobalDnsOverride => "global-dns-override",
        DnsSourceLayer::TailscaleMagicDns => "tailscale-magic-dns",
        DnsSourceLayer::Default => "default",
    }
}

fn format_fake_ip_verdict(verdict: crate::domain::FakeIpVerdict) -> &'static str {
    use crate::domain::FakeIpVerdict;
    match verdict {
        FakeIpVerdict::DnsDisabled => "dns-disabled",
        FakeIpVerdict::NotFakeIpMode => "not-fake-ip-mode",
        FakeIpVerdict::RawIpNoDns => "raw-ip (no DNS lookup)",
        FakeIpVerdict::FakeIp => "fake-ip",
        FakeIpVerdict::RealIp => "real-ip (bypassed)",
        FakeIpVerdict::FakeIpUnlessDynamicFilter => "fake-ip (unless dynamic filter matches)",
        FakeIpVerdict::RealIpUnlessDynamicFilter => "real-ip (unless dynamic filter matches)",
        FakeIpVerdict::RuleModeDynamic => "rule-mode (evaluated dynamically by Mihomo)",
    }
}

fn format_explain_dns(output: &ExplainDnsOutput) -> String {
    use std::fmt::Write as _;
    let snap = &output.snapshot;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "DNS: {} [source: {}]",
        if snap.dns_enabled {
            "enabled"
        } else {
            "disabled"
        },
        format_dns_source_layer(snap.dns_enabled_source)
    );
    if let Some(ref name) = snap.profile_name {
        let id = snap
            .profile_id
            .as_ref()
            .map(crate::domain::ProfileId::as_str)
            .unwrap_or("-");
        let _ = writeln!(out, "Profile: {name} ({id})");
    }
    let _ = writeln!(
        out,
        "Effective Source: {} (global override: {})",
        format_dns_source_layer(snap.effective_source),
        if snap.dns_override_active {
            "on"
        } else {
            "off"
        }
    );
    let _ = writeln!(
        out,
        "Mode: {} [{}]",
        snap.enhanced_mode.as_deref().unwrap_or("default"),
        format_dns_source_layer(snap.enhanced_mode_source)
    );
    if let Some(ref range) = snap.fake_ip_range {
        let _ = writeln!(
            out,
            "Fake-IP Range: {range} [{}]",
            format_dns_source_layer(snap.fake_ip_range_source)
        );
    }
    let _ = writeln!(
        out,
        "Fake-IP Filter Mode: {} [{}]",
        snap.fake_ip_filter_mode.as_str(),
        format_dns_source_layer(snap.fake_ip_filter_mode_source)
    );

    if let Some(ref exp) = output.explanation {
        let _ = writeln!(
            out,
            "\nDomain Lookup: {} ({:?})",
            exp.normalized_target, exp.target_kind
        );
        let _ = writeln!(
            out,
            "  Fake-IP: {}",
            format_fake_ip_verdict(exp.fake_ip_verdict)
        );
        if let Some(ref hit) = exp.matched_fake_ip_filter {
            let _ = writeln!(
                out,
                "  Matched fake-ip-filter: {} [{}]",
                hit.pattern,
                format_dns_source_layer(hit.source)
            );
        }
        if !exp.skipped_dynamic_filters.is_empty() {
            let _ = writeln!(
                out,
                "  Dynamic filters not evaluated locally: {}",
                exp.skipped_dynamic_filters.join(", ")
            );
        }
        if let Some(ref policy) = exp.matched_policy {
            let _ = writeln!(
                out,
                "  Matched nameserver-policy: {} (clause: {}) -> {} [{}]",
                policy.pattern,
                policy.matched_clause,
                policy.servers.join(", "),
                format_dns_source_layer(policy.source)
            );
        } else if !exp.upstream_servers.is_empty() {
            let _ = writeln!(out, "  Upstream nameserver (default):");
            for server in &exp.upstream_servers {
                let _ = writeln!(
                    out,
                    "    - {} [{}]",
                    server.value,
                    format_dns_source_layer(server.source)
                );
            }
            if !exp.fallback_servers.is_empty() {
                let _ = writeln!(out, "  Fallback nameserver:");
                for server in &exp.fallback_servers {
                    let _ = writeln!(
                        out,
                        "    - {} [{}]",
                        server.value,
                        format_dns_source_layer(server.source)
                    );
                }
            }
        }
        if !exp.skipped_dynamic_policies.is_empty() {
            let _ = writeln!(
                out,
                "  Dynamic policies not evaluated locally: {}",
                exp.skipped_dynamic_policies.join(", ")
            );
        }
    }

    for (label, entries) in [
        ("Nameserver", &snap.nameserver),
        ("Fallback", &snap.fallback),
        ("Default Nameserver", &snap.default_nameserver),
        ("Proxy Server Nameserver", &snap.proxy_server_nameserver),
        ("Direct Nameserver", &snap.direct_nameserver),
    ] {
        if !entries.is_empty() {
            let _ = writeln!(out, "\n{label} ({}):", entries.len());
            for entry in entries {
                let _ = writeln!(
                    out,
                    "  - {} [{}]",
                    entry.value,
                    format_dns_source_layer(entry.source)
                );
            }
        }
    }
    if !snap.nameserver_policy.is_empty() {
        let _ = writeln!(
            out,
            "\nNameserver Policy ({}):",
            snap.nameserver_policy.len()
        );
        for entry in &snap.nameserver_policy {
            let _ = writeln!(
                out,
                "  - {}: {} [{}]",
                entry.pattern,
                entry.servers.join(", "),
                format_dns_source_layer(entry.source)
            );
        }
    }
    if !snap.fake_ip_filter.is_empty() {
        let _ = writeln!(out, "\nFake-IP Filter ({}):", snap.fake_ip_filter.len());
        for entry in &snap.fake_ip_filter {
            let _ = writeln!(
                out,
                "  - {} [{}]",
                entry.value,
                format_dns_source_layer(entry.source)
            );
        }
    }
    if snap.credentials_redacted {
        let _ = writeln!(
            out,
            "\nNote: sensitive URL credentials/tokens were redacted."
        );
    }
    out
}

fn format_mode(mode: &ModeOutput) -> String {
    format!("Mode set to {:?} ({})\n", mode.mode, mode.summary)
}

fn format_select(select: &SelectOutput) -> String {
    format!(
        "Selected {} -> {} ({})\n",
        select.group, select.proxy, select.summary
    )
}

fn format_add_rule(result: &AddRuleOutput) -> String {
    let mut out = format!(
        "{}: {} ({})\n",
        if result.dry_run { "Dry-run" } else { "Pinned" },
        result.rule,
        result.summary
    );
    if let Some(ref yaml) = result.next_merge_yaml {
        out.push_str("--- next merge.yaml ---\n");
        out.push_str(yaml);
        if !yaml.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn format_merge_preview(preview: &MergePreviewOutput) -> String {
    let mut out = format!("Profile: {}\n", preview.profile_id.as_str());
    if preview.changes.is_empty() {
        out.push_str("No effective changes.\n");
        return out;
    }
    out.push_str(&format!(
        "Changed keys: {}\n",
        preview.changed_keys.join(", ")
    ));
    for change in &preview.changes {
        out.push_str(&format!("\n[{}] {}\n", change.change_kind, change.key));
        if let Some(ref before) = change.before {
            out.push_str("--- before ---\n");
            out.push_str(before);
            if !before.ends_with('\n') {
                out.push('\n');
            }
        }
        if let Some(ref after) = change.after {
            out.push_str("+++ after +++\n");
            out.push_str(after);
            if !after.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out.push_str(&format!("\nNote: {}\n", preview.note));
    out
}

fn format_merge_apply(apply: &MergeApplyOutput) -> String {
    format!("Merge applied ({})\n", apply.summary)
}

pub fn cli_help_text() -> &'static str {
    "Usage: verge-gpui cli [OPTIONS] <COMMAND>\n\
\n\
Global Options:\n\
  --json                 Emit machine-readable JSON output\n\
  --socket <path>        Override Verge daemon.sock path\n\
  -h, --help             Show this help message\n\
\n\
Read-Only Commands:\n\
  status                 Core version, mode, network/TUN, system proxy, active profile\n\
  proxies                Proxy groups, selected nodes, and latest recorded delays\n\
  connections [opts]     Active connections (--host <substr> --chain <substr> --limit <n>)\n\
  rules [opts]           Active routing rules (--query <substr> --limit <n>)\n\
  logs [opts]            Recent redacted daemon/core logs (--level <lvl> --limit <n>)\n\
  doctor                 Local Network Doctor findings, static audit, failover history\n\
  delay-test <node>      Measure node latency (--url <url> --timeout-ms <ms>)\n\
  explain-rule <target>  Simulate local rule match for a domain, URL, or IP\n\
  explain-dns [target]   Inspect effective DNS config, sources, and domain lookup\n\
  merge preview <src>    Preview merged YAML (<yaml> | --file <path> | -)\n\
\n\
Controlled Write Commands (validated with automatic rollback):\n\
  mode <rule|global|direct>   Switch Mihomo run mode\n\
  select <group> <node>       Select a node in a proxy group\n\
  add-rule <rule> [--dry-run] Prepend/upsert a pinned rule (DOMAIN|DOMAIN-SUFFIX|IP-CIDR|IP-CIDR6)\n\
  merge apply <src>           Validate and apply global merge YAML (<yaml> | --file <path> | -)\n\
"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn parses_read_and_write_cli_invocations_and_global_flags() {
        let parsed = parse_cli_args(&s(&["--json", "--socket", "/tmp/a.sock", "status"])).unwrap();
        assert!(parsed.json);
        assert_eq!(parsed.socket, Some(PathBuf::from("/tmp/a.sock")));
        assert_eq!(parsed.command, CliCommand::Status);

        let parsed = parse_cli_args(&s(&[
            "connections",
            "--host",
            "github",
            "--chain",
            "PROXY",
            "--limit",
            "20",
            "--json",
        ]))
        .unwrap();
        assert!(parsed.json);
        assert_eq!(
            parsed.command,
            CliCommand::Connections {
                host: Some("github".into()),
                chain: Some("PROXY".into()),
                limit: 20
            }
        );

        let parsed = parse_cli_args(&s(&[
            "delay-test",
            "HK-01",
            "--url",
            "https://cp.cloudflare.com/generate_204",
            "--timeout-ms",
            "3000",
        ]))
        .unwrap();
        assert_eq!(
            parsed.command,
            CliCommand::DelayTest {
                proxy: "HK-01".into(),
                url: Some("https://cp.cloudflare.com/generate_204".into()),
                timeout_ms: Some(3000),
            }
        );

        let parsed = parse_cli_args(&s(&["mode", "global"])).unwrap();
        assert_eq!(
            parsed.command,
            CliCommand::Mode {
                mode: RunMode::Global
            }
        );

        let parsed = parse_cli_args(&s(&[
            "add-rule",
            "DOMAIN-SUFFIX,github.com,PROXY",
            "--dry-run",
        ]))
        .unwrap();
        assert_eq!(
            parsed.command,
            CliCommand::AddRule {
                rule: "DOMAIN-SUFFIX,github.com,PROXY".into(),
                dry_run: true,
            }
        );

        let parsed = parse_cli_args(&s(&["merge", "preview", "--file", "/tmp/m.yaml"])).unwrap();
        assert_eq!(
            parsed.command,
            CliCommand::MergePreview {
                input: MergeInput::File(PathBuf::from("/tmp/m.yaml")),
            }
        );

        let parsed = parse_cli_args(&s(&["explain-dns"])).unwrap();
        assert_eq!(parsed.command, CliCommand::ExplainDns { target: None });

        let parsed = parse_cli_args(&s(&["--json", "explain-dns", "www.gstatic.com"])).unwrap();
        assert!(parsed.json);
        assert_eq!(
            parsed.command,
            CliCommand::ExplainDns {
                target: Some("www.gstatic.com".into()),
            }
        );
    }

    #[test]
    fn rejects_invalid_cli_arguments_and_formats_json_output() {
        assert!(parse_cli_args(&s(&["unknown-cmd"])).is_err());
        assert!(parse_cli_args(&s(&["mode", "invalid"])).is_err());
        assert!(parse_cli_args(&s(&["select", "only-group"])).is_err());
        assert!(parse_cli_args(&s(&["connections", "--limit", "abc"])).is_err());
        assert!(parse_cli_args(&s(&["merge", "apply"])).is_err());
        assert!(parse_cli_args(&s(&["explain-dns", "a.com", "b.com"])).is_err());

        let snapshot = crate::domain::EffectiveDnsSnapshot {
            dns_enabled: true,
            dns_enabled_source: crate::domain::DnsSourceLayer::GlobalDnsOverride,
            effective_source: crate::domain::DnsSourceLayer::GlobalDnsOverride,
            dns_override_active: true,
            enhanced_mode: Some("fake-ip".into()),
            enhanced_mode_source: crate::domain::DnsSourceLayer::GlobalDnsOverride,
            nameserver: vec![crate::domain::DnsSourcedEntry {
                value: "https://dns.cloudflare.com/dns-query".into(),
                source: crate::domain::DnsSourceLayer::GlobalDnsOverride,
            }],
            nameserver_policy: vec![crate::domain::DnsPolicyEntry {
                pattern: "+.cn".into(),
                servers: vec!["223.5.5.5".into()],
                source: crate::domain::DnsSourceLayer::Profile,
            }],
            fake_ip_filter: vec![crate::domain::DnsSourcedEntry {
                value: "*.lan".into(),
                source: crate::domain::DnsSourceLayer::GlobalDnsOverride,
            }],
            credentials_redacted: true,
            ..Default::default()
        };
        let explanation = crate::domain::explain_dns_for_domain(&snapshot, "printer.lan").unwrap();
        let output = ExplainDnsOutput {
            snapshot,
            explanation: Some(explanation),
        };
        let human = format_explain_dns(&output);
        assert!(human.contains("DNS: enabled [source: global-dns-override]"));
        assert!(human.contains("Domain Lookup: printer.lan"));
        assert!(human.contains("Fake-IP: real-ip (bypassed)"));
        assert!(human.contains("Matched fake-ip-filter: *.lan [global-dns-override]"));
        assert!(human.contains("sensitive URL credentials/tokens were redacted"));

        let status = StatusOutput {
            core_running: true,
            core_version: Some("1.19.0".into()),
            core_error: None,
            mode: Some(RunMode::Rule),
            network: None,
            system_proxy: None,
            helper: None,
            active_profile: None,
            profile_count: 1,
            data_directory: "/tmp/verge".into(),
        };
        let mut buf = Vec::new();
        render_output(&mut buf, true, &status, format_status).unwrap();
        let decoded: serde_json::Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(decoded["core_running"], true);
        assert_eq!(decoded["core_version"], "1.19.0");
        assert_eq!(decoded["mode"], "rule");
    }
}
