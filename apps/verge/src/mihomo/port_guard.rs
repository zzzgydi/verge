//! Verify that Mihomo's configured proxy port is actually owned by the active
//! supervised Mihomo PID rather than an independent occupying process.
//!
//! Mihomo keeps its REST controller healthy even when binding `mixed-port` fails
//! with `EADDRINUSE` / `WSAEADDRINUSE`. A plain TCP connect check also gives a
//! false positive because it connects to whichever external process holds the
//! port. Platform inspectors here verify actual TCP `LISTEN` socket ownership:
//! - Windows: `GetExtendedTcpTable` (`TCP_TABLE_OWNER_PID_LISTENER`, IPv4 + IPv6)
//!   returns exact owning PIDs across all sessions/elevation levels (including
//!   helper-managed SYSTEM Mihomo), plus `QueryFullProcessImageNameW` for conflict
//!   diagnostics.
//! - macOS: `/usr/sbin/lsof -bw -nP -iTCP:<port> -sTCP:LISTEN -F pcnt` verifies our
//!   same-UID Mihomo (and `--core-watch` child PIDs via `proc_listchildpids`) plus
//!   same-UID conflicting processes, with a non-destructive `TcpListener::bind`
//!   probe when our Mihomo is not listening to catch root/other-UID occupants.
//! - Linux: `/proc/net/tcp` and `/proc/net/tcp6` enumerate every system TCP
//!   `LISTEN` socket (including root-owned ones) by inode, matched against
//!   `/proc/<pid>/fd` for expected PIDs and scanned for conflicting PIDs/names.

use std::{
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use crate::{
    domain::{AppError, ErrorCode},
    i18n::{self, Lang},
};

const JUST_STOPPED_WAIT_TIMEOUT: Duration = Duration::from_millis(500);
const JUST_STOPPED_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ConfiguredProxyListener {
    pub port: u16,
    pub bind_ip: IpAddr,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TcpListenerEntry {
    pub addr: IpAddr,
    pub port: u16,
    /// `None` when the OS confirmed a listener exists (e.g. another user's socket
    /// in Linux `/proc/net/tcp` or macOS `bind` `AddrInUse` fallback) without
    /// exposing its PID to an unprivileged caller.
    pub pid: Option<u32>,
    pub process_name: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PortConflictProcess {
    pub pid: Option<u32>,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ProxyPortStatus {
    Owned,
    Occupied {
        port: u16,
        occupant: PortConflictProcess,
    },
    NotListening {
        endpoint: String,
        port: u16,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TargetHost {
    Ip(IpAddr),
    Localhost,
    CustomFallback,
}

impl TargetHost {
    fn from_host(host: &str) -> Self {
        let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = trimmed.parse::<IpAddr>() {
            Self::Ip(normalize_ip(ip))
        } else if trimmed.eq_ignore_ascii_case("localhost") {
            Self::Localhost
        } else {
            Self::CustomFallback
        }
    }

    fn display_endpoint(self, host: &str, port: u16) -> String {
        let trimmed = host.trim();
        if let Ok(IpAddr::V6(v6)) = trimmed
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
        {
            format!("[{v6}]:{port}")
        } else if trimmed.is_empty() {
            format!("127.0.0.1:{port}")
        } else {
            format!("{trimmed}:{port}")
        }
    }
}

impl ProxyPortStatus {
    pub(crate) fn into_result(self, lang: Lang) -> Result<(), AppError> {
        match self {
            Self::Owned => Ok(()),
            Self::Occupied { port, occupant } => Err(format_conflict_error(lang, port, &occupant)),
            Self::NotListening { endpoint, port } => Err(AppError::new(
                ErrorCode::CoreUnavailable,
                i18n::fmt(
                    lang,
                    "proxy.port_not_listening",
                    &[("port", &port.to_string()), ("endpoint", &endpoint)],
                ),
            )),
        }
    }
}

pub(crate) fn format_conflict_error(
    lang: Lang,
    port: u16,
    occupant: &PortConflictProcess,
) -> AppError {
    let port_text = port.to_string();
    let name = occupant
        .name
        .as_deref()
        .map(sanitize_process_name)
        .filter(|value| !value.is_empty());
    let message = match (name.as_deref(), occupant.pid) {
        (Some(process), Some(pid)) => i18n::fmt(
            lang,
            "proxy.port_conflict_process",
            &[
                ("port", &port_text),
                ("process", process),
                ("pid", &pid.to_string()),
            ],
        ),
        (None, Some(pid)) => i18n::fmt(
            lang,
            "proxy.port_conflict_pid",
            &[("port", &port_text), ("pid", &pid.to_string())],
        ),
        (Some(process), None) => i18n::fmt(
            lang,
            "proxy.port_conflict_process",
            &[("port", &port_text), ("process", process), ("pid", "?")],
        ),
        (None, None) => i18n::fmt(lang, "proxy.port_conflict_unknown", &[("port", &port_text)]),
    };
    AppError::new(ErrorCode::Conflict, message)
}

pub(crate) fn configured_proxy_listener_from_file(
    config_path: &Path,
) -> Result<Option<ConfiguredProxyListener>, AppError> {
    let yaml = fs::read_to_string(config_path)
        .map_err(|error| AppError::new(ErrorCode::CoreUnavailable, error.to_string()))?;
    configured_proxy_listener_from_yaml(&yaml)
}

pub(crate) fn configured_proxy_listener_from_yaml(
    yaml: &str,
) -> Result<Option<ConfiguredProxyListener>, AppError> {
    let value: serde_yaml::Value = serde_yaml::from_str(yaml)
        .map_err(|_| AppError::new(ErrorCode::CoreUnavailable, "invalid runtime config"))?;
    Ok(configured_listener(&value))
}

pub(super) fn configured_listener(value: &serde_yaml::Value) -> Option<ConfiguredProxyListener> {
    let port = ["mixed-port", "port"].into_iter().find_map(|key| {
        value
            .get(key)
            .and_then(serde_yaml::Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .filter(|port| *port > 0)
    })?;
    let allow_lan = value
        .get("allow-lan")
        .and_then(serde_yaml::Value::as_bool)
        .unwrap_or(false);
    let bind_ip = if allow_lan {
        value
            .get("bind-address")
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|address| !address.is_empty() && *address != "*")
            .and_then(|address| address.parse::<IpAddr>().ok())
            .map(normalize_ip)
            .filter(|ip| !ip.is_unspecified())
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    Some(ConfiguredProxyListener { port, bind_ip })
}

/// Only for cold starts. A running core may legitimately own this port
/// during validation. The supervisor checks again immediately before spawn.
pub(crate) fn check_startup_proxy_port(path: &Path, lang: Lang) -> Result<(), AppError> {
    let Some(listener) = configured_proxy_listener_from_file(path)? else {
        return Ok(());
    };
    let check = || check_proxy_port_available(listener.bind_ip, listener.port, lang);
    match check() {
        // Another proxy may still be shutting down. Report the owner only
        // if the port stays busy, without trusting or stopping that process.
        Err(error) if error.code == ErrorCode::Conflict => {
            thread::sleep(JUST_STOPPED_WAIT_TIMEOUT);
            check()
        }
        result => result,
    }
}

/// Check before saving a new proxy port or launching Mihomo whether any other
/// process is already listening on `(bind_ip, port)`.
pub(crate) fn check_proxy_port_available(
    bind_ip: IpAddr,
    port: u16,
    lang: Lang,
) -> Result<(), AppError> {
    ensure_port_available_for_start(bind_ip, port, None, lang)
}

/// Pre-start check: reject immediately when an independent process occupies the
/// configured proxy port. If the only occupant is the exact PID this supervisor
/// just stopped, wait briefly for OS socket teardown before declaring a conflict.
pub(crate) fn ensure_port_available_for_start(
    bind_ip: IpAddr,
    port: u16,
    just_stopped_pid: Option<u32>,
    lang: Lang,
) -> Result<(), AppError> {
    let bind_ip = normalize_ip(bind_ip);
    let deadline = Instant::now() + JUST_STOPPED_WAIT_TIMEOUT;
    loop {
        let listeners = inspect_tcp_listeners(port, &[])?;
        if let Err(occupant) = evaluate_prestart_availability(&listeners, bind_ip, port) {
            if just_stopped_pid.is_some()
                && occupant.pid == just_stopped_pid
                && Instant::now() < deadline
            {
                thread::sleep(JUST_STOPPED_POLL_INTERVAL);
                continue;
            }
            return Err(format_conflict_error(lang, port, &occupant));
        }
        #[cfg(target_os = "macos")]
        if probe_bind_occupied(bind_ip, port) {
            if just_stopped_pid.is_some() && Instant::now() < deadline {
                thread::sleep(JUST_STOPPED_POLL_INTERVAL);
                continue;
            }
            return Err(format_conflict_error(
                lang,
                port,
                &PortConflictProcess {
                    pid: None,
                    name: None,
                },
            ));
        }
        return Ok(());
    }
}

/// Verify that `supervisor_pid` (or its direct `--core-watch` child on Unix TUN)
/// owns the TCP `LISTEN` socket serving `(host, port)` with no conflicting
/// process taking precedence.
pub(crate) fn verify_proxy_listener_owned(
    host: &str,
    port: u16,
    supervisor_pid: u32,
    include_children: bool,
    lang: Lang,
) -> Result<(), AppError> {
    let expected_pids = expand_expected_pids(supervisor_pid, include_children);
    let target = TargetHost::from_host(host);
    let listeners = inspect_tcp_listeners(port, &expected_pids)?;
    let status = evaluate_port_ownership(
        &listeners,
        target,
        &target.display_endpoint(host, port),
        port,
        &expected_pids,
    );
    #[cfg(target_os = "macos")]
    let status = refine_macos_not_listening(status, target, port);
    status.into_result(lang)
}

#[cfg(target_os = "macos")]
fn refine_macos_not_listening(
    status: ProxyPortStatus,
    target: TargetHost,
    port: u16,
) -> ProxyPortStatus {
    let ProxyPortStatus::NotListening { .. } = status else {
        return status;
    };
    let ips: &[IpAddr] = match target {
        TargetHost::Ip(ip) => {
            return if probe_bind_occupied(ip, port) {
                ProxyPortStatus::Occupied {
                    port,
                    occupant: PortConflictProcess {
                        pid: None,
                        name: None,
                    },
                }
            } else {
                status
            };
        }
        TargetHost::Localhost => &[
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ],
        TargetHost::CustomFallback => &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
    };
    if ips.iter().any(|ip| probe_bind_occupied(*ip, port)) {
        ProxyPortStatus::Occupied {
            port,
            occupant: PortConflictProcess {
                pid: None,
                name: None,
            },
        }
    } else {
        status
    }
}

#[cfg(target_os = "macos")]
fn probe_bind_occupied(ip: IpAddr, port: u16) -> bool {
    match std::net::TcpListener::bind(std::net::SocketAddr::new(ip, port)) {
        Ok(listener) => {
            drop(listener);
            false
        }
        Err(error) => matches!(
            error.kind(),
            std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
        ),
    }
}

fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

fn sanitize_process_name(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AddressMatch {
    None,
    Wildcard,
    Exact,
}

fn classify_match(listener_addr: IpAddr, target_ip: IpAddr) -> AddressMatch {
    let listener_addr = normalize_ip(listener_addr);
    let target_ip = normalize_ip(target_ip);
    if listener_addr == target_ip {
        return AddressMatch::Exact;
    }
    match (listener_addr, target_ip) {
        (IpAddr::V4(v4), IpAddr::V4(_)) if v4.is_unspecified() => AddressMatch::Wildcard,
        // Dual-stack `[::]` accepts IPv4 loopback connections on Windows, macOS, and Linux.
        (IpAddr::V6(v6), IpAddr::V4(_)) if v6.is_unspecified() => AddressMatch::Wildcard,
        (IpAddr::V6(v6), IpAddr::V6(_)) if v6.is_unspecified() => AddressMatch::Wildcard,
        _ => AddressMatch::None,
    }
}

fn evaluate_single_ip_ownership(
    listeners: &[TcpListenerEntry],
    target_ip: IpAddr,
    endpoint: &str,
    port: u16,
    expected_pids: &[u32],
) -> ProxyPortStatus {
    let mut expected_exact = false;
    let mut unexpected_exact: Option<PortConflictProcess> = None;
    let mut expected_wildcard = false;
    let mut unexpected_wildcard: Option<PortConflictProcess> = None;

    for entry in listeners.iter().filter(|entry| entry.port == port) {
        let is_expected = entry.pid.is_some_and(|pid| expected_pids.contains(&pid));
        match classify_match(entry.addr, target_ip) {
            AddressMatch::Exact => {
                if is_expected {
                    expected_exact = true;
                } else if unexpected_exact.is_none() {
                    unexpected_exact = Some(PortConflictProcess {
                        pid: entry.pid,
                        name: entry.process_name.clone(),
                    });
                }
            }
            AddressMatch::Wildcard => {
                if is_expected {
                    expected_wildcard = true;
                } else if unexpected_wildcard.is_none() {
                    unexpected_wildcard = Some(PortConflictProcess {
                        pid: entry.pid,
                        name: entry.process_name.clone(),
                    });
                }
            }
            AddressMatch::None => {}
        }
    }

    // Exact listeners take precedence over wildcards. Any unexpected exact
    // listener conflicts even if our core bound a wildcard (or shared the port).
    if let Some(occupant) = unexpected_exact {
        return ProxyPortStatus::Occupied { port, occupant };
    }
    if expected_exact {
        return ProxyPortStatus::Owned;
    }
    if let Some(occupant) = unexpected_wildcard {
        return ProxyPortStatus::Occupied { port, occupant };
    }
    if expected_wildcard {
        return ProxyPortStatus::Owned;
    }
    ProxyPortStatus::NotListening {
        endpoint: endpoint.to_owned(),
        port,
    }
}

fn evaluate_port_ownership(
    listeners: &[TcpListenerEntry],
    target: TargetHost,
    endpoint: &str,
    port: u16,
    expected_pids: &[u32],
) -> ProxyPortStatus {
    match target {
        TargetHost::Ip(ip) => {
            evaluate_single_ip_ownership(listeners, ip, endpoint, port, expected_pids)
        }
        TargetHost::CustomFallback => evaluate_single_ip_ownership(
            listeners,
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            endpoint,
            port,
            expected_pids,
        ),
        TargetHost::Localhost => {
            let v4 = evaluate_single_ip_ownership(
                listeners,
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                endpoint,
                port,
                expected_pids,
            );
            let v6 = evaluate_single_ip_ownership(
                listeners,
                IpAddr::V6(Ipv6Addr::LOCALHOST),
                endpoint,
                port,
                expected_pids,
            );
            match (&v4, &v6) {
                (ProxyPortStatus::Occupied { .. }, _) => v4,
                (_, ProxyPortStatus::Occupied { .. }) => v6,
                (ProxyPortStatus::Owned, _) | (_, ProxyPortStatus::Owned) => ProxyPortStatus::Owned,
                _ => v4,
            }
        }
    }
}

fn evaluate_prestart_availability(
    listeners: &[TcpListenerEntry],
    bind_ip: IpAddr,
    port: u16,
) -> Result<(), PortConflictProcess> {
    let mut wildcard_conflict: Option<PortConflictProcess> = None;
    for entry in listeners.iter().filter(|entry| entry.port == port) {
        match classify_match(entry.addr, bind_ip) {
            AddressMatch::Exact => {
                return Err(PortConflictProcess {
                    pid: entry.pid,
                    name: entry.process_name.clone(),
                });
            }
            AddressMatch::Wildcard if wildcard_conflict.is_none() => {
                wildcard_conflict = Some(PortConflictProcess {
                    pid: entry.pid,
                    name: entry.process_name.clone(),
                });
            }
            AddressMatch::Wildcard | AddressMatch::None => {}
        }
    }
    if let Some(occupant) = wildcard_conflict {
        return Err(occupant);
    }
    Ok(())
}

// ============================================================================
// Pure cross-platform parsers (compiled & tested on all targets)
// ============================================================================

#[cfg(any(target_os = "windows", test))]
fn decode_windows_ipv4(local_addr: u32) -> Ipv4Addr {
    Ipv4Addr::from(local_addr.to_ne_bytes())
}

#[cfg(any(target_os = "windows", test))]
fn decode_windows_tcp_port(local_port: u32) -> u16 {
    u16::from_be_bytes(((local_port & 0xffff) as u16).to_ne_bytes())
}

#[cfg(any(target_os = "macos", test))]
fn parse_lsof_tcp_listeners(output: &str) -> Vec<TcpListenerEntry> {
    #[derive(Clone, Copy, Eq, PartialEq)]
    enum Family {
        V4,
        V6,
    }

    let mut entries = Vec::new();
    let mut current_pid: Option<u32> = None;
    let mut current_name: Option<String> = None;
    let mut current_family: Option<Family> = None;

    for line in output.lines() {
        let Some((prefix, rest)) = line.as_bytes().split_first() else {
            continue;
        };
        let rest = std::str::from_utf8(rest).unwrap_or_default();
        match *prefix {
            b'p' => {
                current_pid = rest.trim().parse::<u32>().ok();
                current_name = None;
                current_family = None;
            }
            b'c' => {
                let sanitized = sanitize_process_name(rest);
                current_name = (!sanitized.is_empty()).then_some(sanitized);
            }
            b'f' => {
                current_family = None;
            }
            b't' => {
                current_family = match rest.trim() {
                    "IPv4" => Some(Family::V4),
                    "IPv6" => Some(Family::V6),
                    _ => None,
                };
            }
            b'n' => {
                let Some((addr, port)) =
                    parse_lsof_name_field(rest.trim(), current_family == Some(Family::V6))
                else {
                    continue;
                };
                let entry = TcpListenerEntry {
                    addr: normalize_ip(addr),
                    port,
                    pid: current_pid,
                    process_name: current_name.clone(),
                };
                if !entries.iter().any(|existing: &TcpListenerEntry| {
                    existing.addr == entry.addr
                        && existing.port == entry.port
                        && existing.pid == entry.pid
                }) {
                    entries.push(entry);
                }
            }
            _ => {}
        }
    }
    entries
}

#[cfg(any(target_os = "macos", test))]
fn parse_lsof_name_field(raw: &str, ipv6_hint: bool) -> Option<(IpAddr, u16)> {
    // Listening sockets in `lsof -nP -F n` look like:
    //   `127.0.0.1:7897`, `[::1]:7897`, `[::]:7897`, `[fe80::1%en0]:7897`, `*:7897`.
    if raw.contains("->") {
        return None;
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let (host, port_str) = rest.split_once("]:")?;
        let host = host.split('%').next().unwrap_or(host);
        let ip: Ipv6Addr = host.parse().ok()?;
        let port: u16 = port_str.parse().ok()?;
        return Some((IpAddr::V6(ip), port));
    }
    let (host, port_str) = raw.rsplit_once(':')?;
    let port: u16 = port_str.parse().ok()?;
    if host == "*" {
        let ip = if ipv6_hint {
            IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        } else {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        };
        return Some((ip, port));
    }
    let ip: IpAddr = host.parse().ok()?;
    Some((ip, port))
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_net_tcp(content: &str, ipv6: bool, port: u16) -> Vec<(IpAddr, u16, u64)> {
    let mut rows = Vec::new();
    for line in content.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(_slot) = fields.next() else { continue };
        let Some(local) = fields.next() else { continue };
        let Some(_remote) = fields.next() else {
            continue;
        };
        let Some(state) = fields.next() else { continue };
        // `0A` = TCP_LISTEN
        if !state.eq_ignore_ascii_case("0A") {
            continue;
        }
        // Remaining fields: tx/rx(4), tr/tm(5), retrnsmt(6), uid(7), timeout(8), inode(9)
        let Some(inode_str) = fields.nth(5) else {
            continue;
        };
        let Ok(inode) = inode_str.parse::<u64>() else {
            continue;
        };
        let Some((hex_ip, hex_port)) = local.split_once(':') else {
            continue;
        };
        let Ok(local_port) = u16::from_str_radix(hex_port, 16) else {
            continue;
        };
        if local_port != port {
            continue;
        }
        let Some(addr) = parse_proc_hex_ip(hex_ip, ipv6) else {
            continue;
        };
        rows.push((normalize_ip(addr), local_port, inode));
    }
    rows
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_hex_ip(hex: &str, ipv6: bool) -> Option<IpAddr> {
    if !ipv6 {
        if hex.len() != 8 {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        return Some(IpAddr::V4(Ipv4Addr::from(value.to_ne_bytes())));
    }
    if hex.len() != 32 {
        return None;
    }
    let mut octets = [0_u8; 16];
    for chunk in 0..4 {
        let word = u32::from_str_radix(&hex[chunk * 8..(chunk + 1) * 8], 16).ok()?;
        octets[chunk * 4..(chunk + 1) * 4].copy_from_slice(&word.to_ne_bytes());
    }
    Some(IpAddr::V6(Ipv6Addr::from(octets)))
}

#[cfg(any(target_os = "linux", test))]
fn parse_socket_inode(link_target: &str) -> Option<u64> {
    link_target
        .strip_prefix("socket:[")
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|value| value.parse::<u64>().ok())
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_stat_ppid(stat: &str) -> Option<u32> {
    // Format: `<pid> (<comm possibly with spaces or ')'>) <state> <ppid> ...`
    let after_comm = stat.rsplit_once(')')?.1;
    let mut fields = after_comm.split_whitespace();
    let _state = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

// ============================================================================
// Platform-specific listener inspection & PID expansion
// ============================================================================

#[cfg(target_os = "windows")]
fn expand_expected_pids(supervisor_pid: u32, _include_children: bool) -> Vec<u32> {
    vec![supervisor_pid]
}

#[cfg(target_os = "windows")]
fn inspect_tcp_listeners(
    port: u16,
    expected_pids: &[u32],
) -> Result<Vec<TcpListenerEntry>, AppError> {
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let mut entries = Vec::new();
    for family in [AF_INET, AF_INET6] {
        query_windows_tcp(family, port, &mut entries)?;
    }
    // Resolve process names lazily only for non-expected PIDs so happy-path
    // health checks never call OpenProcess.
    for entry in &mut entries {
        if let Some(pid) = entry.pid
            && !expected_pids.contains(&pid)
        {
            entry.process_name = windows_process_name(pid);
        }
    }
    Ok(entries)
}

#[cfg(target_os = "windows")]
fn query_windows_tcp(
    family: u16,
    port: u16,
    entries: &mut Vec<TcpListenerEntry>,
) -> Result<(), AppError> {
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_SUPPORTED, NO_ERROR,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
        MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET6;

    let mut size: u32 = 0;
    let mut buffer: Vec<u32> = Vec::new();
    for _ in 0..4 {
        let ptr = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let status = unsafe {
            GetExtendedTcpTable(
                ptr,
                &raw mut size,
                0,
                u32::from(family),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            let words = (size as usize).div_ceil(size_of::<u32>()).max(1);
            buffer.resize(words, 0);
            continue;
        }
        if family == AF_INET6 && status == ERROR_NOT_SUPPORTED {
            return Ok(());
        }
        if status != NO_ERROR {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("GetExtendedTcpTable({family}) failed with Win32 error {status}"),
            ));
        }

        // The Win32 listener tables start with a DWORD count. Both row types
        // contain only DWORDs and byte arrays, aligned by the u32 buffer.
        let Some(&count) = buffer.first() else {
            return Ok(());
        };
        let mut add = |addr: IpAddr, raw_port, pid| {
            if decode_windows_tcp_port(raw_port) == port {
                entries.push(TcpListenerEntry {
                    addr: normalize_ip(addr),
                    port,
                    pid: Some(pid),
                    process_name: None,
                });
            }
        };
        if family == AF_INET6 {
            let offset = offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
            let rows = unsafe { table_rows::<MIB_TCP6ROW_OWNER_PID>(&buffer, count, offset)? };
            for row in rows {
                add(
                    Ipv6Addr::from(row.ucLocalAddr).into(),
                    row.dwLocalPort,
                    row.dwOwningPid,
                );
            }
        } else {
            let offset = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
            let rows = unsafe { table_rows::<MIB_TCPROW_OWNER_PID>(&buffer, count, offset)? };
            for row in rows {
                add(
                    decode_windows_ipv4(row.dwLocalAddr).into(),
                    row.dwLocalPort,
                    row.dwOwningPid,
                );
            }
        }
        return Ok(());
    }
    Err(AppError::new(
        ErrorCode::PlatformFailed,
        "TCP listener table kept changing",
    ))
}

#[cfg(windows)]
unsafe fn table_rows<T>(buffer: &[u32], count: u32, offset: usize) -> Result<&[T], AppError> {
    let bytes = std::mem::size_of_val(buffer);
    if offset > bytes || count as usize > (bytes - offset) / std::mem::size_of::<T>() {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "Invalid TCP listener table",
        ));
    }
    // SAFETY: the caller chooses the matching Win32 table type and aligned
    // offset, and the range was checked above.
    Ok(unsafe {
        std::slice::from_raw_parts(buffer.as_ptr().byte_add(offset).cast(), count as usize)
    })
}

#[cfg(target_os = "windows")]
fn windows_process_name(pid: u32) -> Option<String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    if pid == 0 {
        return Some("System Idle Process".into());
    }
    if pid == 4 {
        return Some("System".into());
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut buffer = [0_u16; 1024];
    let mut length = buffer.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle.as_raw_handle(),
            0,
            buffer.as_mut_ptr(),
            &raw mut length,
        )
    };
    if ok == 0 || length == 0 {
        return None;
    }
    let path = OsString::from_wide(&buffer[..length as usize]);
    let name = Path::new(&path)
        .file_name()
        .and_then(|value| value.to_str())
        .map(sanitize_process_name)?;
    (!name.is_empty()).then_some(name)
}

#[cfg(target_os = "macos")]
fn expand_expected_pids(supervisor_pid: u32, include_children: bool) -> Vec<u32> {
    let mut pids = vec![supervisor_pid];
    if !include_children {
        return pids;
    }
    let parent = supervisor_pid as libc::pid_t;
    let estimated = unsafe { libc::proc_listchildpids(parent, std::ptr::null_mut(), 0) };
    if estimated <= 0 {
        return pids;
    }
    let capacity = (estimated as usize).saturating_add(8);
    let mut children = vec![0 as libc::pid_t; capacity];
    let bytes = (children.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let actual = unsafe { libc::proc_listchildpids(parent, children.as_mut_ptr().cast(), bytes) };
    if actual > 0 {
        for child in children.into_iter().take(actual as usize) {
            if child > 0 {
                let child = child as u32;
                if !pids.contains(&child) {
                    pids.push(child);
                }
            }
        }
    }
    pids
}

#[cfg(target_os = "macos")]
fn inspect_tcp_listeners(
    port: u16,
    _expected_pids: &[u32],
) -> Result<Vec<TcpListenerEntry>, AppError> {
    use std::process::{Command, Stdio};

    // Skip potentially blocking mount stats and suppress their warnings.
    // Keep stderr for actual errors, including invalid lsof options.
    let output = Command::new("/usr/sbin/lsof")
        .args([
            "-bw",
            "-nP",
            &format!("-iTCP:{port}"),
            "-sTCP:LISTEN",
            "-F",
            "pcnt",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("Failed to inspect TCP listeners via lsof: {error}"),
            )
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    // `lsof` exits with status 1 and empty stdout when no matching listeners exist.
    if !output.status.success() && stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() == Some(1) && stderr.trim().is_empty() {
            return Ok(Vec::new());
        }
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            format!("lsof listener check failed: {}", stderr.trim()),
        ));
    }
    Ok(parse_lsof_tcp_listeners(&stdout))
}

#[cfg(target_os = "linux")]
fn expand_expected_pids(supervisor_pid: u32, include_children: bool) -> Vec<u32> {
    let mut pids = vec![supervisor_pid];
    if !include_children {
        return pids;
    }
    let Ok(entries) = fs::read_dir("/proc") else {
        return pids;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == supervisor_pid {
            continue;
        }
        if let Ok(stat) = fs::read_to_string(entry.path().join("stat"))
            && parse_proc_stat_ppid(&stat) == Some(supervisor_pid)
            && !pids.contains(&pid)
        {
            pids.push(pid);
        }
    }
    pids
}

#[cfg(target_os = "linux")]
fn inspect_tcp_listeners(
    port: u16,
    expected_pids: &[u32],
) -> Result<Vec<TcpListenerEntry>, AppError> {
    use std::collections::{HashMap, HashSet};

    let mut raw_rows = Vec::new();
    let v4 = fs::read_to_string("/proc/net/tcp");
    let v6 = fs::read_to_string("/proc/net/tcp6");
    if v4.is_err() && v6.is_err() {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "Failed to read /proc/net/tcp or /proc/net/tcp6",
        ));
    }
    if let Ok(content) = v4 {
        raw_rows.extend(parse_proc_net_tcp(&content, false, port));
    }
    if let Ok(content) = v6 {
        raw_rows.extend(parse_proc_net_tcp(&content, true, port));
    }
    if raw_rows.is_empty() {
        return Ok(Vec::new());
    }

    let wanted_inodes: HashSet<u64> = raw_rows
        .iter()
        .map(|(_, _, inode)| *inode)
        .filter(|inode| *inode > 0)
        .collect();
    let mut inode_owners: HashMap<u64, (u32, Option<String>)> = HashMap::new();

    // Check expected PIDs first (fast path: usually 1–2 processes).
    for &pid in expected_pids {
        collect_linux_pid_inodes(pid, &wanted_inodes, &mut inode_owners, false);
    }

    // Only scan other `/proc/<pid>/fd` directories if an unexplained listener exists.
    if inode_owners.len() < wanted_inodes.len()
        && let Ok(proc_entries) = fs::read_dir("/proc")
    {
        for entry in proc_entries.flatten() {
            if inode_owners.len() >= wanted_inodes.len() {
                break;
            }
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            if expected_pids.contains(&pid) {
                continue;
            }
            collect_linux_pid_inodes(pid, &wanted_inodes, &mut inode_owners, true);
        }
    }

    Ok(raw_rows
        .into_iter()
        .map(|(addr, local_port, inode)| {
            let (pid, process_name) = inode_owners
                .get(&inode)
                .map(|(pid, name)| (Some(*pid), name.clone()))
                .unwrap_or((None, None));
            TcpListenerEntry {
                addr,
                port: local_port,
                pid,
                process_name,
            }
        })
        .collect())
}

#[cfg(target_os = "linux")]
fn collect_linux_pid_inodes(
    pid: u32,
    wanted: &std::collections::HashSet<u64>,
    owners: &mut std::collections::HashMap<u64, (u32, Option<String>)>,
    read_name: bool,
) {
    let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return;
    };
    let mut cached_name: Option<Option<String>> = None;
    for fd in fds.flatten() {
        let Ok(target) = fs::read_link(fd.path()) else {
            continue;
        };
        let Some(inode) = target.to_str().and_then(parse_socket_inode) else {
            continue;
        };
        if !wanted.contains(&inode) || owners.contains_key(&inode) {
            continue;
        }
        let name = if read_name {
            cached_name
                .get_or_insert_with(|| {
                    fs::read_to_string(format!("/proc/{pid}/comm"))
                        .ok()
                        .map(|text| sanitize_process_name(&text))
                        .filter(|text| !text.is_empty())
                })
                .clone()
        } else {
            None
        };
        owners.insert(inode, (pid, name));
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn expand_expected_pids(supervisor_pid: u32, _include_children: bool) -> Vec<u32> {
    vec![supervisor_pid]
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn inspect_tcp_listeners(
    _port: u16,
    _expected_pids: &[u32],
) -> Result<Vec<TcpListenerEntry>, AppError> {
    Err(AppError::new(
        ErrorCode::PlatformFailed,
        "TCP listener PID verification is unsupported on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(addr: &str, port: u16, pid: Option<u32>, name: Option<&str>) -> TcpListenerEntry {
        TcpListenerEntry {
            addr: addr.parse().unwrap(),
            port,
            pid,
            process_name: name.map(str::to_owned),
        }
    }

    #[test]
    fn ownership_matrix_rejects_external_exact_shadowing_and_shared_binds() {
        let port = 7897;
        // 1. Owned directly on 127.0.0.1.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("127.0.0.1", port, Some(100), Some("verge-mihomo"))],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Owned
        );

        // 2. Owned via wildcard 0.0.0.0 or dual-stack [::].
        for wildcard in ["0.0.0.0", "::"] {
            assert_eq!(
                evaluate_port_ownership(
                    &[entry(wildcard, port, Some(100), Some("verge-mihomo"))],
                    TargetHost::from_host("127.0.0.1"),
                    "127.0.0.1:7897",
                    port,
                    &[100],
                ),
                ProxyPortStatus::Owned
            );
        }

        // 3. External process on exact 127.0.0.1 shadows our wildcard listener.
        assert_eq!(
            evaluate_port_ownership(
                &[
                    entry("0.0.0.0", port, Some(100), Some("verge-mihomo")),
                    entry("127.0.0.1", port, Some(999), Some("python.exe")),
                ],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Occupied {
                port,
                occupant: PortConflictProcess {
                    pid: Some(999),
                    name: Some("python.exe".into()),
                },
            }
        );

        // 4. Shared exact bind (SO_REUSEADDR / SO_REUSEPORT hijacking) still conflicts.
        assert_eq!(
            evaluate_port_ownership(
                &[
                    entry("127.0.0.1", port, Some(100), Some("verge-mihomo")),
                    entry("127.0.0.1", port, Some(888), Some("clash.exe")),
                ],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Occupied {
                port,
                occupant: PortConflictProcess {
                    pid: Some(888),
                    name: Some("clash.exe".into()),
                },
            }
        );

        // 5. External wildcard occupant when our core failed to bind.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("0.0.0.0", port, Some(777), Some("caddy"))],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Occupied {
                port,
                occupant: PortConflictProcess {
                    pid: Some(777),
                    name: Some("caddy".into()),
                },
            }
        );

        // 6. Hidden PID (e.g. root process on Linux `/proc/net/tcp`) still conflicts.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("127.0.0.1", port, None, None)],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Occupied {
                port,
                occupant: PortConflictProcess {
                    pid: None,
                    name: None,
                },
            }
        );

        // 7. IPv4-mapped IPv6 address matches IPv4 target.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("::ffff:127.0.0.1", port, Some(100), None)],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Owned
        );

        // 8. Watchdog child PID in expected_pids is accepted.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("127.0.0.1", port, Some(101), Some("verge-mihomo"))],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100, 101],
            ),
            ProxyPortStatus::Owned
        );

        // 9. `localhost` accepts IPv4-only Mihomo, but flags an unexpected `::1` occupant.
        assert_eq!(
            evaluate_port_ownership(
                &[entry("127.0.0.1", port, Some(100), None)],
                TargetHost::from_host("localhost"),
                "localhost:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Owned
        );
        assert_eq!(
            evaluate_port_ownership(
                &[
                    entry("127.0.0.1", port, Some(100), None),
                    entry("::1", port, Some(555), Some("other")),
                ],
                TargetHost::from_host("localhost"),
                "localhost:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::Occupied {
                port,
                occupant: PortConflictProcess {
                    pid: Some(555),
                    name: Some("other".into()),
                },
            }
        );

        // 10. Unbound port reports NotListening.
        assert_eq!(
            evaluate_port_ownership(
                &[],
                TargetHost::from_host("127.0.0.1"),
                "127.0.0.1:7897",
                port,
                &[100],
            ),
            ProxyPortStatus::NotListening {
                endpoint: "127.0.0.1:7897".into(),
                port,
            }
        );
    }

    #[test]
    fn windows_iphelper_decoders_handle_network_byte_order() {
        let local_addr = u32::from_ne_bytes([127, 0, 0, 1]);
        assert_eq!(decode_windows_ipv4(local_addr), Ipv4Addr::LOCALHOST);

        let port_bytes = 7897_u16.to_be_bytes();
        let low_u16 = u16::from_ne_bytes(port_bytes);
        let raw_dword = u32::from(low_u16) | 0xABCD_0000;
        assert_eq!(decode_windows_tcp_port(raw_dword), 7897);
    }

    #[test]
    fn cold_start_rechecks_a_listener_that_is_shutting_down() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        fs::write(&path, format!("mixed-port: {port}\n")).unwrap();
        let old_core = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(listener);
        });
        check_startup_proxy_port(&path, Lang::En).unwrap();
        old_core.join().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn closed_proxy_listener_does_not_block_startup_during_time_wait() {
        use std::io::Read;
        use std::net::{TcpListener, TcpStream};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        // The server closes first, leaving TIME_WAIT on the former proxy port.
        drop(accepted);
        assert_eq!(client.read(&mut [0]).unwrap(), 0);
        drop(client);
        drop(listener);
        check_proxy_port_available(addr.ip(), addr.port(), Lang::En).unwrap();
    }

    #[test]
    fn macos_lsof_parser_handles_ipv4_ipv6_wildcards_and_spaces_in_names() {
        let sample = "\
p36390
cverge-mihomo
f5
tIPv4
n127.0.0.1:7897
f7
tIPv6
n*:7897
p42707
cOrbStack Network Helper
f10
tIPv4
n127.0.0.1:32222
f11
tIPv4
n127.0.0.1:32222
f12
tIPv6
n[::1]:32222
f13
tIPv6
n[fe80::1%en0]:32222
";
        let parsed = parse_lsof_tcp_listeners(sample);
        assert_eq!(
            parsed,
            vec![
                entry("127.0.0.1", 7897, Some(36390), Some("verge-mihomo")),
                entry("::", 7897, Some(36390), Some("verge-mihomo")),
                entry(
                    "127.0.0.1",
                    32222,
                    Some(42707),
                    Some("OrbStack Network Helper")
                ),
                entry("::1", 32222, Some(42707), Some("OrbStack Network Helper")),
                entry(
                    "fe80::1",
                    32222,
                    Some(42707),
                    Some("OrbStack Network Helper")
                ),
            ]
        );
    }

    #[test]
    fn linux_proc_parsers_decode_listen_rows_inodes_and_ppids() {
        let v4_hex = format!("{:08X}", u32::from_ne_bytes([127, 0, 0, 1]));
        let v4_table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
               0: {v4_hex}:1ED9 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 54321 1 0\n\
               1: {v4_hex}:1ED9 {v4_hex}:C000 01 00000000:00000000 00:00000000 00000000  1000        0 99999 1 0\n"
        );
        assert_eq!(
            parse_proc_net_tcp(&v4_table, false, 7897),
            vec![(IpAddr::V4(Ipv4Addr::LOCALHOST), 7897, 54321)]
        );

        let v6_words = [0_u32, 0_u32, 0_u32, u32::from_ne_bytes([0, 0, 0, 1])];
        let v6_hex = format!(
            "{:08X}{:08X}{:08X}{:08X}",
            v6_words[0], v6_words[1], v6_words[2], v6_words[3]
        );
        let v6_table = format!(
            "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
               0: {v6_hex}:1ED9 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 77777 1 0\n"
        );
        assert_eq!(
            parse_proc_net_tcp(&v6_table, true, 7897),
            vec![(IpAddr::V6(Ipv6Addr::LOCALHOST), 7897, 77777)]
        );

        assert_eq!(parse_socket_inode("socket:[54321]"), Some(54321));
        assert_eq!(parse_socket_inode("pipe:[1234]"), None);
        assert_eq!(
            parse_proc_stat_ppid("4321 (verge (helper) ) S 1234 1234 1234 0 -1"),
            Some(1234)
        );
    }

    #[test]
    fn configured_proxy_listener_extracts_mixed_port_fallback_and_bind_address() {
        assert_eq!(
            configured_proxy_listener_from_yaml("mode: rule\n").unwrap(),
            None
        );
        assert_eq!(
            configured_proxy_listener_from_yaml("mixed-port: 7897\nport: 7890\n").unwrap(),
            Some(ConfiguredProxyListener {
                port: 7897,
                bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            })
        );
        assert_eq!(
            configured_proxy_listener_from_yaml("mixed-port: 0\nport: 7890\n").unwrap(),
            Some(ConfiguredProxyListener {
                port: 7890,
                bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            })
        );
        assert_eq!(
            configured_proxy_listener_from_yaml(
                "mixed-port: 7897\nallow-lan: true\nbind-address: 192.168.1.20\n"
            )
            .unwrap(),
            Some(ConfiguredProxyListener {
                port: 7897,
                bind_ip: "192.168.1.20".parse().unwrap(),
            })
        );
        // `bind-address` is ignored when `allow-lan: false`.
        assert_eq!(
            configured_proxy_listener_from_yaml(
                "mixed-port: 7897\nallow-lan: false\nbind-address: 192.168.1.20\n"
            )
            .unwrap(),
            Some(ConfiguredProxyListener {
                port: 7897,
                bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            })
        );
    }

    #[test]
    fn localized_conflict_errors_include_port_occupant_and_remediation_without_control_chars() {
        let occupant = PortConflictProcess {
            pid: Some(4321),
            name: Some("evil\napp\t.exe".into()),
        };
        for lang in [Lang::En, Lang::ZhCn] {
            let err = format_conflict_error(lang, 7897, &occupant);
            assert_eq!(err.code, ErrorCode::Conflict);
            assert!(err.message.contains("7897"), "{}", err.message);
            assert!(err.message.contains("4321"), "{}", err.message);
            assert!(err.message.contains("evil app .exe"), "{}", err.message);
            assert!(
                !err.message.chars().any(char::is_control),
                "control char in {}",
                err.message
            );
        }
        let unknown = format_conflict_error(
            Lang::ZhCn,
            7897,
            &PortConflictProcess {
                pid: None,
                name: None,
            },
        );
        assert!(unknown.message.contains("7897"));
        assert!(unknown.message.contains("设置 → 网络"));
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn live_os_listener_check_verifies_exact_pid_and_rejects_mismatched_pid() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let self_pid = std::process::id();
        let other_pid = if self_pid == u32::MAX {
            self_pid - 1
        } else {
            self_pid + 1
        };

        // Owned by current process PID -> passes.
        verify_proxy_listener_owned("127.0.0.1", port, self_pid, false, Lang::En).unwrap();

        // Same port is TCP-connectable, but owned by self_pid != other_pid -> MUST reject!
        let conflict =
            verify_proxy_listener_owned("127.0.0.1", port, other_pid, false, Lang::En).unwrap_err();
        assert_eq!(conflict.code, ErrorCode::Conflict);
        assert!(
            conflict.message.contains(&port.to_string()),
            "{}",
            conflict.message
        );
        assert!(
            conflict.message.contains(&self_pid.to_string()),
            "expected real occupying PID {self_pid} in {}",
            conflict.message
        );

        // Pre-start availability check rejects occupied port.
        let prestart =
            check_proxy_port_available(IpAddr::V4(Ipv4Addr::LOCALHOST), port, Lang::ZhCn)
                .unwrap_err();
        assert_eq!(prestart.code, ErrorCode::Conflict);
        assert!(prestart.message.contains(&port.to_string()));

        // After releasing listener, ownership check reports NotListening (CoreUnavailable).
        drop(listener);
        let unbound =
            verify_proxy_listener_owned("127.0.0.1", port, self_pid, false, Lang::En).unwrap_err();
        assert_eq!(unbound.code, ErrorCode::CoreUnavailable);
        assert!(unbound.message.contains(&port.to_string()));
    }
}
