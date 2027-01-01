use super::*;
use crate::{
    config::FileProfileStore,
    domain::{
        ProxyGroup, ProxySnapshot, RunMode, SystemProxyState, SystemProxyTarget,
        TailscaleOutboundMode, apply_tailscale_exit_nodes, tailscale_outbound_mode,
    },
    mihomo::{ControllerTransport, MihomoClient, TcpControllerTransport},
    platform::MacSystemProxy,
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Context {
    #[cfg_attr(not(unix), allow(dead_code))]
    pub socket: PathBuf,
    pub controller: Option<(SocketAddr, String)>,
    pub data_dir: PathBuf,
    pub profiles: FileProfileStore,
    pub services: Vec<String>,
    pub recovery: PathBuf,
    pub target: Option<SystemProxyTarget>,
    pub helper_socket: PathBuf,
    pub tun_connected: bool,
    pub errors: Option<usize>,
    pub connections: Option<usize>,
    pub epoch: Arc<AtomicU64>,
    pub active_probes: bool,
    pub sample_cursor: u64,
}

impl Context {
    pub fn client(&self) -> Result<MihomoClient<TcpControllerTransport>, AppError> {
        let runtime_config_path =
            crate::config::DataPaths::new(&self.data_dir).runtime_config_yaml();
        #[cfg(unix)]
        {
            if let Some((addr, secret)) = &self.controller
                && !self.socket.exists()
            {
                return Ok(MihomoClient::new(TcpControllerTransport::new(
                    *addr,
                    secret.clone(),
                    Duration::from_secs(2),
                )?)
                .with_runtime_config_path(runtime_config_path));
            }
            Ok(MihomoClient::new(TcpControllerTransport::unix(
                self.socket.clone(),
                Duration::from_secs(2),
            )?)
            .with_runtime_config_path(runtime_config_path))
        }
        #[cfg(not(unix))]
        {
            let Some((addr, secret)) = &self.controller else {
                return Err(error("optimization.core_unavailable"));
            };
            Ok(MihomoClient::new(TcpControllerTransport::new(
                *addr,
                secret.clone(),
                Duration::from_secs(2),
            )?)
            .with_runtime_config_path(runtime_config_path))
        }
    }
    pub fn baseline(&self, snapshot: &ProxySnapshot, mode: RunMode) -> Result<String, AppError> {
        let network = self.client()?.network_settings()?;
        #[cfg(unix)]
        let (identity, modified) = if let Ok(socket) = std::fs::metadata(&self.socket) {
            use std::os::unix::fs::MetadataExt as _;
            (socket.ino(), socket.ctime())
        } else if let Some((addr, _)) = self.controller {
            (u64::from(addr.port()), 0_i64)
        } else {
            return Err(error("optimization.stale"));
        };
        #[cfg(not(unix))]
        let (identity, modified) = {
            let Some((addr, _)) = self.controller else {
                return Err(error("optimization.stale"));
            };
            let runtime_path = crate::config::DataPaths::new(&self.data_dir).runtime_config_yaml();
            let runtime_modified = std::fs::metadata(&runtime_path)
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0_i64, |duration| duration.as_secs() as i64);
            (u64::from(addr.port()), runtime_modified)
        };
        Ok(super::digest(format!(
            "{}:{:?}:{mode:?}:{}:{}:{network:?}:{}:{}",
            self.profiles.preview_digest()?,
            snapshot.groups,
            fingerprint()?,
            self.epoch.load(Ordering::Relaxed),
            identity,
            modified
        )))
    }
}

/// Hash active interface addresses locally. No addresses or interface names leave this function.
pub(crate) fn fingerprint() -> Result<String, AppError> {
    #[cfg(unix)]
    {
        use std::{
            ffi::CStr,
            net::{Ipv4Addr, Ipv6Addr},
        };
        let mut first = std::ptr::null_mut();
        // SAFETY: getifaddrs owns this linked list until freeifaddrs; sockaddr family guards casts.
        unsafe {
            if libc::getifaddrs(&mut first) != 0 {
                return Err(error("optimization.network_unknown"));
            }
            let mut entries = Vec::new();
            let mut item = first;
            while !item.is_null() {
                let interface = &*item;
                if !interface.ifa_addr.is_null() && interface.ifa_flags & libc::IFF_UP as u32 != 0 {
                    let name = CStr::from_ptr(interface.ifa_name).to_string_lossy();
                    let address = match (*interface.ifa_addr).sa_family as i32 {
                        libc::AF_INET => Some(
                            Ipv4Addr::from(
                                (*(interface.ifa_addr as *const libc::sockaddr_in))
                                    .sin_addr
                                    .s_addr
                                    .to_ne_bytes(),
                            )
                            .to_string(),
                        ),
                        libc::AF_INET6 => Some(
                            Ipv6Addr::from(
                                (*(interface.ifa_addr as *const libc::sockaddr_in6))
                                    .sin6_addr
                                    .s6_addr,
                            )
                            .to_string(),
                        ),
                        _ => None,
                    };
                    if let Some(address) = address {
                        entries.push(format!("{name}:{address}"));
                    }
                }
                item = interface.ifa_next;
            }
            libc::freeifaddrs(first);
            if entries.is_empty() {
                return Err(error("optimization.network_unknown"));
            }
            entries.sort();
            Ok(super::digest(entries.join("\n")))
        }
    }
    #[cfg(not(unix))]
    {
        Ok(super::digest("windows-local-network"))
    }
}

pub(super) fn leaf(snapshot: &ProxySnapshot, name: &str) -> Option<String> {
    let mut current = name;
    let mut visited = std::collections::HashSet::new();
    loop {
        if !visited.insert(current) || visited.len() > 16 {
            return None;
        }
        if let Some(group) = snapshot.groups.iter().find(|g| g.name == current) {
            current = group.selected.as_deref()?;
        } else {
            return eligible(snapshot, current).then(|| current.to_owned());
        }
    }
}

pub(super) fn eligible(snapshot: &ProxySnapshot, name: &str) -> bool {
    !snapshot.groups.iter().any(|g| g.name == name)
        && snapshot.proxies.get(name).is_some_and(|p| {
            !["Direct", "Reject", "RejectDrop", "Pass", "Compatible"]
                .iter()
                .any(|s| p.kind.eq_ignore_ascii_case(s))
                && tailscale_outbound_mode(name, p, None) != TailscaleOutboundMode::TailnetOnly
        })
        && !["DIRECT", "REJECT", "REJECT-DROP", "PASS", "COMPATIBLE"].contains(&name)
        && super::sanitize_label(name) == name
        && !name.is_empty()
}

pub(super) fn selected_group<'a>(
    snapshot: &'a ProxySnapshot,
    name: &str,
) -> Option<&'a ProxyGroup> {
    snapshot.groups.iter().find(|g| {
        g.name == name
            && g.kind.eq_ignore_ascii_case("selector")
            && super::sanitize_label(&g.name) == g.name
            && g.selected
                .as_deref()
                .is_some_and(|n| g.members.iter().any(|m| m == n) && eligible(snapshot, n))
    })
}

pub(super) fn load_active_yaml(profiles: &FileProfileStore) -> Option<serde_yaml::Value> {
    if let Ok(bytes) = profiles.runtime_bytes()
        && let Ok(yaml) = serde_yaml::from_slice::<serde_yaml::Value>(&bytes)
    {
        return Some(yaml);
    }
    let id = profiles.selected()?;
    let merged = profiles.merged_yaml(id).ok()?;
    serde_yaml::from_str::<serde_yaml::Value>(&merged).ok()
}

fn split_rule_top_level(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in line.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(line[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(line[start..].trim());
    parts
}

/// Extract proxy/group targets referenced by active routing rules in `yaml`.
/// Prioritizes the `MATCH`/`FINAL` default route target first, followed by other
/// rule-referenced targets (including reachable `sub-rules`) in declaration order.
pub(super) fn ordered_rule_targets(yaml: &serde_yaml::Value) -> Vec<String> {
    let mut match_target: Option<String> = None;
    let mut others: Vec<String> = Vec::new();
    let mut pending_sub_rules = std::collections::VecDeque::new();
    let mut visited_sub_rules = std::collections::HashSet::new();

    let parse_rule_line =
        |line: &str,
         match_target: &mut Option<String>,
         others: &mut Vec<String>,
         pending_sub_rules: &mut std::collections::VecDeque<String>| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return;
            }
            let parts = split_rule_top_level(trimmed);
            if parts.len() >= 2
                && (parts[0].eq_ignore_ascii_case("MATCH")
                    || parts[0].eq_ignore_ascii_case("FINAL"))
            {
                if !parts[1].is_empty() {
                    let target = parts[1].to_owned();
                    if match_target.is_none() {
                        *match_target = Some(target);
                    } else if !others.contains(&target) {
                        others.push(target);
                    }
                }
            } else if parts.len() >= 3 && parts[0].eq_ignore_ascii_case("SUB-RULE") {
                if !parts[2].is_empty() {
                    pending_sub_rules.push_back(parts[2].to_owned());
                }
            } else if parts.len() >= 3 && !parts[2].is_empty() {
                let target = parts[2].to_owned();
                if !others.contains(&target) {
                    others.push(target);
                }
            }
        };

    if let Some(rules) = yaml.get("rules").and_then(serde_yaml::Value::as_sequence) {
        for item in rules {
            if let Some(line) = item.as_str() {
                parse_rule_line(line, &mut match_target, &mut others, &mut pending_sub_rules);
            }
        }
    }

    while let Some(sub_name) = pending_sub_rules.pop_front() {
        if !visited_sub_rules.insert(sub_name.clone()) {
            continue;
        }
        if let Some(sub_rules) = yaml
            .get("sub-rules")
            .and_then(serde_yaml::Value::as_mapping)
            .and_then(|map| map.get(serde_yaml::Value::String(sub_name)))
            .and_then(serde_yaml::Value::as_sequence)
        {
            for item in sub_rules {
                if let Some(line) = item.as_str() {
                    parse_rule_line(line, &mut match_target, &mut others, &mut pending_sub_rules);
                }
            }
        }
    }

    let mut ordered = Vec::new();
    if let Some(primary) = match_target {
        ordered.push(primary);
    }
    for target in others {
        if !ordered.contains(&target) {
            ordered.push(target);
        }
    }
    ordered
}

/// Follow a proxy group's currently selected chain (cycle-guarded) and return the
/// active Selector group whose currently selected member is an eligible leaf proxy.
pub(super) fn resolve_active_selector_on_chain<'a>(
    snapshot: &'a ProxySnapshot,
    start: &str,
) -> Option<&'a ProxyGroup> {
    let mut current = start;
    let mut visited = std::collections::HashSet::new();
    loop {
        if !visited.insert(current) || visited.len() > 16 {
            return None;
        }
        if let Some(group) = selected_group(snapshot, current) {
            return Some(group);
        }
        let group = snapshot.groups.iter().find(|g| g.name == current)?;
        let next = group.selected.as_deref()?;
        if !snapshot.groups.iter().any(|g| g.name == next) {
            return None;
        }
        current = next;
    }
}

/// Resolve active / rule-referenced leaf proxy nodes to probe for Network Doctor.
///
/// Unused / unreferenced proxy groups (not referenced by active routing rules,
/// not on the active primary selected chain, and not explicitly configured in
/// `explicit_target_groups`) are excluded so their unreachable nodes never cause
/// false-positive Abnormal verdicts.
pub(super) fn active_probe_nodes(
    proxies: &ProxySnapshot,
    mode: RunMode,
    active_yaml: Option<&serde_yaml::Value>,
    explicit_target_groups: &[String],
) -> Vec<String> {
    if mode == RunMode::Direct {
        return Vec::new();
    }
    fn push_leaf(proxies: &ProxySnapshot, nodes: &mut Vec<String>, target: &str) {
        if let Some(node) = leaf(proxies, target)
            && !nodes.contains(&node)
        {
            nodes.push(node);
        }
    }

    let mut nodes = Vec::new();
    if mode == RunMode::Global {
        push_leaf(proxies, &mut nodes, "GLOBAL");
        for group in explicit_target_groups {
            push_leaf(proxies, &mut nodes, group);
        }
        return nodes;
    }
    let rule_targets = active_yaml.map(ordered_rule_targets).unwrap_or_default();
    if !rule_targets.is_empty() {
        for target in &rule_targets {
            if target != "GLOBAL" {
                push_leaf(proxies, &mut nodes, target);
            }
        }
        for group in explicit_target_groups {
            if group != "GLOBAL" {
                push_leaf(proxies, &mut nodes, group);
            }
        }
        return nodes;
    }
    for group in explicit_target_groups {
        if group != "GLOBAL" {
            push_leaf(proxies, &mut nodes, group);
        }
    }
    for g in &proxies.groups {
        if g.name == "GLOBAL" {
            continue;
        }
        push_leaf(proxies, &mut nodes, &g.name);
    }
    nodes
}

pub(super) struct Pending {
    pub plan: Plan,
    pub baseline: String,
    pub created: Instant,
}

pub(super) struct CheckResult {
    pub report: Report,
    pub pending: Option<Pending>,
}

fn finding(report: &mut Report, code: &str, severity: Severity, detail: impl Into<String>) {
    report.findings.push(Finding {
        code: code.into(),
        severity,
        detail: detail.into(),
    });
}

pub(super) fn measure<T: ControllerTransport>(
    client: &mut MihomoClient<T>,
    node: &str,
    report: &mut Report,
    cancel: &AtomicBool,
    deadline: Instant,
) {
    for (target, url) in PROBES.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) || Instant::now() + Duration::from_secs(5) > deadline {
            report.partial = true;
            return;
        }
        report.measurements.push(Measurement {
            node: node.into(),
            target,
            delay_ms: client.delay(node, url, 2000).ok().filter(|d| *d > 0),
            captured_at: now(),
        });
    }
}

pub(super) fn healthy(report: &Report, node: &str) -> bool {
    (0..PROBES.len()).all(|target| {
        report
            .measurements
            .iter()
            .any(|m| m.node == node && m.target == target && m.delay_ms.is_some_and(|ms| ms > 0))
    })
}

pub(super) fn failed_twice(report: &Report, node: &str) -> bool {
    (0..PROBES.len()).all(|target| {
        report
            .measurements
            .iter()
            .filter(|m| m.node == node && m.target == target && m.delay_ms.is_none())
            .count()
            >= 2
    })
}

pub(crate) fn proxy_severity(
    platform: &Result<SystemProxyState, AppError>,
    target: Option<&SystemProxyTarget>,
) -> Severity {
    match (platform, target) {
        // An owned proxy keeps the original settings on disk until it is disabled.
        (Ok(state), Some(target)) if target.matches(state) => Severity::Pass,
        (Ok(_), Some(_)) => Severity::Warning,
        (Ok(state), None) if state.recovery_pending => Severity::Warning,
        (Ok(_), None) => Severity::Notice,
        _ => Severity::Unknown,
    }
}

pub(super) fn sampled_nodes(nodes: &[String], cursor: u64, limit: usize) -> Vec<&String> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let start = (cursor % nodes.len() as u64) as usize;
    nodes
        .iter()
        .cycle()
        .skip(start)
        .take(limit.min(nodes.len()))
        .collect()
}

/// Pure deterministic static audit of the compiled Mihomo runtime YAML.
/// Emits bounded diagnostic tags only (never user domains, secrets, or raw rules).
pub(crate) fn audit_runtime_yaml(
    yaml: &serde_yaml::Value,
    mixed_port_required: bool,
) -> (Severity, String) {
    let mut warnings = Vec::new();
    let mut notices = Vec::new();

    let dns_enabled = yaml["dns"]["enable"].as_bool().unwrap_or(false);
    let enhanced_mode = yaml["dns"]["enhanced-mode"].as_str().unwrap_or("");
    if enhanced_mode.eq_ignore_ascii_case("fake-ip") && !dns_enabled {
        warnings.push("fake-ip-without-dns".to_string());
    }
    let has_separate_listener = yaml["port"].as_u64().is_some_and(|port| port > 0)
        || yaml["socks-port"].as_u64().is_some_and(|port| port > 0);
    let tun_enabled_in_yaml = yaml["tun"]["enable"].as_bool().unwrap_or(false);
    if yaml["mixed-port"].as_u64() == Some(0)
        && (mixed_port_required || (!tun_enabled_in_yaml && !has_separate_listener))
    {
        warnings.push("mixed-port=0".to_string());
    }
    if yaml["tcp-concurrent"].as_bool() != Some(true) {
        notices.push("tcp-concurrent=off".to_string());
    }
    if let Some(rules) = yaml["rules"].as_sequence() {
        let process_rules = rules
            .iter()
            .filter_map(|entry| entry.as_str())
            .filter(|rule| {
                let upper = rule.trim_start().to_ascii_uppercase();
                upper.starts_with("PROCESS-NAME,") || upper.starts_with("PROCESS-PATH,")
            })
            .count();
        if process_rules > 0 {
            notices.push(format!("process-rules={process_rules}"));
        }
    }
    let mut all = warnings.clone();
    all.extend(notices.clone());
    if !warnings.is_empty() {
        (Severity::Warning, all.join("; "))
    } else if !notices.is_empty() {
        (Severity::Notice, all.join("; "))
    } else {
        (Severity::Pass, "clean".into())
    }
}

pub(super) fn check(
    context: &Context,
    id: u64,
    group: Option<&str>,
    background: bool,
    cancel: &AtomicBool,
    publish: impl Fn(&Report),
) -> Result<CheckResult, AppError> {
    check_with_targets(context, id, group, background, &[], cancel, publish)
}

pub(super) fn check_with_targets(
    context: &Context,
    id: u64,
    group: Option<&str>,
    background: bool,
    explicit_target_groups: &[String],
    cancel: &AtomicBool,
    publish: impl Fn(&Report),
) -> Result<CheckResult, AppError> {
    if group.is_some() && !context.active_probes {
        return Err(error("optimization.probes_required"));
    }
    let start = Instant::now();
    let deadline = start + Duration::from_secs(if group.is_some() { 45 } else { 30 });
    let mut report = Report {
        id,
        captured_at: now(),
        background,
        ..Default::default()
    };
    let mut pending = None;
    finding(
        &mut report,
        "profile",
        if context.profiles.selected().is_some() {
            Severity::Pass
        } else {
            Severity::Unknown
        },
        "",
    );
    publish(&report);
    let mut client = context.client()?;
    if client.version().is_err() {
        finding(&mut report, "core", Severity::Warning, "");
        report.partial = true;
    } else {
        finding(&mut report, "core", Severity::Pass, "");
        let mode = client.mode()?;
        if mode == RunMode::Direct && group.is_some() {
            return Err(error("optimization.group_unavailable"));
        }
        let tailscale_exit_nodes = context.profiles.tailscale_exit_nodes();
        let mut proxies = client.proxy_groups()?;
        apply_tailscale_exit_nodes(&mut proxies, &tailscale_exit_nodes);
        let baseline = context.baseline(&proxies, mode)?;
        report.groups = proxies
            .groups
            .iter()
            .filter(|g| selected_group(&proxies, &g.name).is_some())
            .take(32)
            .map(|g| g.name.clone())
            .collect();
        let platform = MacSystemProxy::system(context.recovery.clone()).state(&context.services);
        let proxy_severity = proxy_severity(&platform, context.target.as_ref());
        finding(&mut report, "system_proxy", proxy_severity, "");
        let helper_readiness = crate::platform::MacHelperClient::new(&context.helper_socket)
            .tun_lease_readiness_for_data_dir(Some(&context.data_dir));
        match client.network_settings() {
            Ok(network) => {
                finding(
                    &mut report,
                    "tun",
                    if network.tun_enabled && !context.tun_connected {
                        Severity::Warning
                    } else {
                        Severity::Notice
                    },
                    "",
                );
                let (helper_sev, helper_detail) = match (network.tun_enabled, helper_readiness) {
                    (true, crate::platform::HelperTunReadiness::Ready) => (Severity::Pass, "ready"),
                    (true, crate::platform::HelperTunReadiness::NotInstalled) => {
                        (Severity::Warning, "missing")
                    }
                    (true, crate::platform::HelperTunReadiness::Incompatible) => {
                        (Severity::Warning, "incompatible")
                    }
                    (false, crate::platform::HelperTunReadiness::Ready) => {
                        (Severity::Pass, "ready")
                    }
                    (false, crate::platform::HelperTunReadiness::NotInstalled) => {
                        (Severity::Notice, "optional")
                    }
                    (false, crate::platform::HelperTunReadiness::Incompatible) => {
                        (Severity::Notice, "incompatible")
                    }
                };
                finding(&mut report, "helper", helper_sev, helper_detail);
            }
            Err(_) => {
                finding(&mut report, "tun", Severity::Unknown, "");
                finding(
                    &mut report,
                    "helper",
                    match helper_readiness {
                        crate::platform::HelperTunReadiness::Ready => Severity::Pass,
                        crate::platform::HelperTunReadiness::NotInstalled
                        | crate::platform::HelperTunReadiness::Incompatible => Severity::Notice,
                    },
                    match helper_readiness {
                        crate::platform::HelperTunReadiness::Ready => "ready",
                        crate::platform::HelperTunReadiness::NotInstalled => "optional",
                        crate::platform::HelperTunReadiness::Incompatible => "incompatible",
                    },
                );
            }
        }
        let runtime_yaml = context
            .profiles
            .runtime_bytes()
            .ok()
            .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok());
        let dns = runtime_yaml
            .as_ref()
            .and_then(|yaml| yaml["dns"]["enable"].as_bool());
        finding(
            &mut report,
            "dns",
            if dns == Some(true) {
                Severity::Notice
            } else {
                Severity::Unknown
            },
            "",
        );
        if let Some(yaml) = &runtime_yaml {
            let (audit_sev, audit_detail) = audit_runtime_yaml(yaml, context.target.is_some());
            finding(&mut report, "config_audit", audit_sev, audit_detail);
        }
        finding(
            &mut report,
            "logs",
            match context.errors {
                Some(0) => Severity::Notice,
                Some(_) => Severity::Warning,
                None => Severity::Unknown,
            },
            context.errors.map(|n| n.to_string()).unwrap_or_default(),
        );
        finding(
            &mut report,
            "connections",
            if context.connections.is_some() {
                Severity::Notice
            } else {
                Severity::Unknown
            },
            context
                .connections
                .map(|n| n.to_string())
                .unwrap_or_default(),
        );
        publish(&report);
        if !context.active_probes {
            finding(&mut report, "probes_disabled", Severity::Unknown, "");
        } else if let Some(group_name) = group {
            let selected = selected_group(&proxies, group_name)
                .ok_or_else(|| error("optimization.group_unavailable"))?;
            let previous = selected.selected.as_ref().unwrap();
            measure(&mut client, previous, &mut report, cancel, deadline);
            publish(&report);
            if healthy(&report, previous) {
                report.outcome = Some("optimization.no_change".into());
            } else if !report.partial && !cancel.load(Ordering::Relaxed) {
                measure(&mut client, previous, &mut report, cancel, deadline);
                publish(&report);
                if !failed_twice(&report, previous) {
                    report.outcome = Some("optimization.inconclusive".into());
                } else {
                    for candidate in selected
                        .members
                        .iter()
                        .filter(|n| *n != previous && eligible(&proxies, n))
                        .take(3)
                    {
                        measure(&mut client, candidate, &mut report, cancel, deadline);
                        publish(&report);
                        if healthy(&report, candidate) {
                            let mut random = [0u8; 16];
                            getrandom::fill(&mut random)
                                .map_err(|_| error("optimization.failed"))?;
                            let plan = Plan {
                                id: hex::encode(random),
                                group: group_name.into(),
                                previous: previous.clone(),
                                proposed: candidate.clone(),
                                expires_at: now() + 120,
                            };
                            report.plan = Some(plan.clone());
                            pending = Some(Pending {
                                plan,
                                baseline: baseline.clone(),
                                created: Instant::now(),
                            });
                            break;
                        }
                        if report.partial || cancel.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    if pending.is_none() {
                        report.outcome = Some("optimization.no_candidate".into());
                    }
                }
            }
        } else if mode == RunMode::Direct {
            finding(&mut report, "direct_mode", Severity::Notice, "");
        } else {
            let active_yaml = runtime_yaml
                .as_ref()
                .cloned()
                .or_else(|| load_active_yaml(&context.profiles));
            let nodes =
                active_probe_nodes(&proxies, mode, active_yaml.as_ref(), explicit_target_groups);
            if nodes.is_empty() {
                finding(&mut report, "routes", Severity::Unknown, "");
            }
            if nodes.len() > 3 {
                report.partial = true;
            }
            for node in sampled_nodes(
                &nodes,
                context.sample_cursor,
                if background { 1 } else { 3 },
            ) {
                measure(&mut client, node, &mut report, cancel, deadline);
                publish(&report);
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
            }
            if background && nodes.len() > 1 {
                report.partial = true;
            }
        }
        let latest = client.proxy_groups()?;
        if context.baseline(&latest, client.mode()?)? != baseline {
            report.partial = true;
            report.plan = None;
            pending = None;
            finding(&mut report, "stale", Severity::Unknown, "");
        }
    }
    report.cancelled = cancel.load(Ordering::Relaxed);
    if report.cancelled {
        report.plan = None;
        pending = None;
    }
    report.completed_at = now();
    Ok(CheckResult { report, pending })
}

pub(super) fn apply(
    context: &Context,
    pending: &Pending,
    report: &mut Report,
    intent: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    if !context.active_probes {
        return Err(error("optimization.probes_required"));
    }
    let tailscale_exit_nodes = context.profiles.tailscale_exit_nodes();
    apply_verified_with_tailscale(
        &mut context.client()?,
        pending,
        report,
        |snapshot, mode| context.baseline(snapshot, mode),
        intent,
        &tailscale_exit_nodes,
    )
}

#[cfg(test)]
pub(super) fn apply_verified<T: ControllerTransport>(
    client: &mut MihomoClient<T>,
    pending: &Pending,
    report: &mut Report,
    baseline: impl Fn(&ProxySnapshot, RunMode) -> Result<String, AppError>,
    intent: impl FnOnce() -> Result<(), AppError>,
) -> Result<(), AppError> {
    apply_verified_with_tailscale(client, pending, report, baseline, intent, &HashMap::new())
}

pub(super) fn apply_verified_with_tailscale<T: ControllerTransport>(
    client: &mut MihomoClient<T>,
    pending: &Pending,
    report: &mut Report,
    baseline: impl Fn(&ProxySnapshot, RunMode) -> Result<String, AppError>,
    intent: impl FnOnce() -> Result<(), AppError>,
    tailscale_exit_nodes: &HashMap<String, bool>,
) -> Result<(), AppError> {
    let plan = &pending.plan;
    if pending.created.elapsed() > Duration::from_secs(120) {
        return Err(error("optimization.expired"));
    }
    let mut proxies = client.proxy_groups()?;
    apply_tailscale_exit_nodes(&mut proxies, tailscale_exit_nodes);
    let mode = client.mode()?;
    if baseline(&proxies, mode)? != pending.baseline {
        return Err(error("optimization.stale"));
    }
    let group = selected_group(&proxies, &plan.group).ok_or_else(|| error("optimization.stale"))?;
    if group.selected.as_ref() != Some(&plan.previous)
        || !group.members.contains(&plan.proposed)
        || !eligible(&proxies, &plan.proposed)
    {
        return Err(error("optimization.stale"));
    }
    let mut expected = proxies.clone();
    expected
        .groups
        .iter_mut()
        .find(|g| g.name == plan.group)
        .unwrap()
        .selected = Some(plan.proposed.clone());
    let expected_baseline = baseline(&expected, mode)?;
    if baseline(&proxies, mode)? != pending.baseline {
        return Err(error("optimization.stale"));
    }
    // Persist an intent before the first write. A crash must never look like a successful check.
    intent()?;
    // A failed write can still have reached the core. Always read it back before deciding recovery.
    let _write = client.select_proxy(&plan.group, &plan.proposed);
    let after = client.proxy_groups()?;
    let selected = after
        .groups
        .iter()
        .find(|g| g.name == plan.group)
        .and_then(|g| g.selected.as_ref());
    if selected == Some(&plan.previous) {
        report.outcome = Some("optimization.not_applied".into());
        return Ok(());
    }
    if selected != Some(&plan.proposed) {
        return Err(error("optimization.apply_unknown"));
    }
    if baseline(&after, client.mode()?)? != expected_baseline {
        return Err(error("optimization.apply_unknown"));
    }
    let mut verification = Report::default();
    measure(
        client,
        &plan.proposed,
        &mut verification,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(12),
    );
    let success = healthy(&verification, &plan.proposed);
    report.measurements.extend(verification.measurements);
    let current = client.proxy_groups()?;
    if baseline(&current, client.mode()?)? != expected_baseline {
        return Err(error("optimization.apply_unknown"));
    }
    if success {
        report.outcome = Some("optimization.applied".into());
        return Ok(());
    }
    let _restore = client.select_proxy(&plan.group, &plan.previous);
    if client
        .proxy_groups()?
        .groups
        .iter()
        .any(|g| g.name == plan.group && g.selected.as_ref() == Some(&plan.previous))
    {
        report.outcome = Some("optimization.restored".into());
        Ok(())
    } else {
        Err(error("optimization.recovery_failed"))
    }
}
