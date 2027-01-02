use super::*;
use std::{os::fd::AsFd, sync::atomic::AtomicU64};

static NEXT_LEASE_ID: AtomicU64 = AtomicU64::new(1);

fn next_lease_id() -> u64 {
    NEXT_LEASE_ID.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
pub(super) fn serve(stream: UnixStream, tun: &SharedTunBackend, ipv6: bool) -> std::io::Result<()> {
    serve_with_timeout(stream, tun, ipv6, OPERATION_DEADLINE)
}

pub(super) fn serve_with_timeout(
    mut stream: UnixStream,
    tun: &SharedTunBackend,
    ipv6: bool,
    lock_timeout: Duration,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let lease_id = next_lease_id();
    let prepared = (|| {
        let mut backend = try_lock_tun_until(tun, Instant::now() + lock_timeout)?;
        if !backend.tun_fd_lease_supported() {
            return Err(HelperFailure::new(
                "tun_unsupported",
                "Descriptor leases unavailable",
            ));
        }
        let mut config = TunConfig::verge_default();
        config.routes.clear();
        // Mihomo derives its TUN address from fake-ip-range with a /30 prefix.
        config.netmask = "255.255.255.252".into();
        let validated = validate_tun_config(&config, ipv6).map_err(validated_failure)?;
        let device = backend.create_lease(lease_id, &validated)?;
        match backend.lease_descriptor(lease_id, &device) {
            Ok(fd) => Ok((device, fd)),
            Err(error) => {
                let _ = backend.release_lease(lease_id, &device);
                Err(error)
            }
        }
    })();
    let (device, fd) = match prepared {
        Ok(ready) => ready,
        Err(error) => {
            verge_helper_protocol::descriptor::send(&stream, None)?;
            return write_response(&mut stream, &failure_response(error));
        }
    };
    let mut dns = None;
    let result = (|| {
        verge_helper_protocol::descriptor::send(&stream, Some(fd.as_fd()))?;
        drop(fd);
        write_response(
            &mut stream,
            &HelperResponse::TunEnabled {
                device: device.clone(),
            },
        )?;
        let mut signal = [0];
        stream.read_exact(&mut signal)?;
        if signal == *b"Q" {
            return Ok(());
        }
        if signal != *b"R" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid readiness signal",
            ));
        }
        let result = (|| {
            let mut backend = try_lock_tun_until(tun, Instant::now() + lock_timeout)?;
            backend.activate_lease(lease_id, &device, ipv6)?;
            dns = Some(backend.lease_dns_session(lease_id, &device)?);
            Ok::<_, HelperFailure>(())
        })();
        match result {
            Ok(()) => write_response(
                &mut stream,
                &HelperResponse::TunEnabled {
                    device: device.clone(),
                },
            )?,
            Err(error) => {
                write_response(&mut stream, &failure_response(error))?;
                return Ok(());
            }
        }
        stream.set_read_timeout(None)?;
        // A refresh is a hint only. The helper resolves all routes itself.
        // Any failure closes the lease so the daemon's TUN recovery can run.
        #[cfg(target_os = "macos")]
        while stream.read_exact(&mut signal).is_ok() && signal == *b"N" {
            let refresh = try_lock_tun_until(tun, Instant::now() + lock_timeout)
                .and_then(|mut backend| backend.refresh_lease_routes(lease_id, &device, ipv6));
            if let Err(error) = refresh {
                eprintln!("helper: TUN route refresh failed: {}", error.message);
                break;
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = stream.read(&mut signal);
        Ok(())
    })();
    drop(dns);
    let cleanup = try_lock_tun_until(tun, Instant::now() + lock_timeout)
        .and_then(|mut backend| backend.release_lease(lease_id, &device));
    match cleanup {
        Ok(()) => {
            let _ = write_response(&mut stream, &HelperResponse::TunDisabled);
        }
        Err(error) => {
            eprintln!("helper: TUN lease cleanup failed: {}", error.message);
            let _ = write_response(&mut stream, &failure_response(error));
        }
    }
    result
}

#[cfg(any(target_os = "macos", test))]
pub(crate) const TUN_ROUTE_CONFLICT_CODE: &str = "tun_route_conflict";
#[cfg(any(target_os = "macos", test))]
pub(crate) const TUN_ROUTE_CONFLICT_PREFIX: &str = "TUN_ROUTE_CONFLICT:";
#[cfg(any(target_os = "macos", test))]
const MACOS_PRECHECK_BUDGET: Duration = Duration::from_secs(3);
#[cfg(target_os = "macos")]
const MACOS_NETSTAT_MAX_BYTES: usize = 256 * 1024;
#[cfg(target_os = "macos")]
const MACOS_ROUTE_OUTPUT_MAX_BYTES: usize = 16 * 1024;

#[cfg(any(target_os = "macos", test))]
pub(crate) const MACOS_IPV4_CAPTURE_ROUTES: [&str; 8] = [
    "1.0.0.0/8",
    "2.0.0.0/7",
    "4.0.0.0/6",
    "8.0.0.0/5",
    "16.0.0.0/4",
    "32.0.0.0/3",
    "64.0.0.0/2",
    "128.0.0.0/1",
];

#[cfg(any(target_os = "macos", test))]
// Starting at 100::/8 would leave NAT64 (64:ff9b::/96 and
// 64:ff9b:1::/48) outside capture. Keep :: itself on the default route.
pub(crate) const MACOS_IPV6_CAPTURE_ROUTES: [&str; 10] = [
    "40::/10", "80::/9", "100::/8", "200::/7", "400::/6", "800::/5", "1000::/4", "2000::/3",
    "4000::/2", "8000::/1",
];

#[cfg(any(target_os = "macos", test))]
fn capture_prefixes(ipv6: bool) -> &'static [&'static str] {
    if ipv6 {
        &MACOS_IPV6_CAPTURE_ROUTES
    } else {
        &MACOS_IPV4_CAPTURE_ROUTES
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MacScopedRoute {
    pub prefix: &'static str,
    pub gateway: String,
    pub interface: String,
    pub ipv6: bool,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MacRouteEntry {
    pub prefix: &'static str,
    pub interface: String,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MacRouteConflict {
    pub interface: String,
    pub prefixes: Vec<&'static str>,
}

#[cfg(any(target_os = "macos", test))]
impl MacRouteConflict {
    pub(crate) fn to_helper_failure(&self) -> HelperFailure {
        let prefixes = self.prefixes.join(",");
        HelperFailure::new(
            TUN_ROUTE_CONFLICT_CODE,
            format!("{TUN_ROUTE_CONFLICT_PREFIX}{}:{prefixes}", self.interface),
        )
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RouteAddOutcome {
    VerifiedSuccess,
    FileExists,
    WriteError,
    Ambiguous,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PrefixOwnership {
    OwnDevice,
    OtherInterface(String),
    None,
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn normalize_macos_half_prefix(dest: &str, ipv6: bool) -> Option<&'static str> {
    if !ipv6 {
        match dest {
            "0/1" | "0.0/1" | "0.0.0/1" | "0.0.0.0/1" => Some("0.0.0.0/1"),
            "128/1" | "128.0/1" | "128.0.0/1" | "128.0.0.0/1" => Some("128.0.0.0/1"),
            _ => None,
        }
    } else {
        let (addr_str, prefix_len) = dest.split_once('/')?;
        if prefix_len != "1" {
            return None;
        }
        let addr: Ipv6Addr = addr_str.parse().ok()?;
        if addr == Ipv6Addr::UNSPECIFIED {
            Some("::/1")
        } else if addr == Ipv6Addr::new(0x8000, 0, 0, 0, 0, 0, 0, 0) {
            Some("8000::/1")
        } else {
            None
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn normalize_macos_capture_prefix(dest: &str, ipv6: bool) -> Option<&'static str> {
    if !ipv6 {
        match dest {
            "0/1" | "0.0/1" | "0.0.0/1" | "0.0.0.0/1" => Some("0.0.0.0/1"),
            "1" | "1/8" | "1.0/8" | "1.0.0/8" | "1.0.0.0/8" => Some("1.0.0.0/8"),
            "2/7" | "2.0/7" | "2.0.0/7" | "2.0.0.0/7" => Some("2.0.0.0/7"),
            "4/6" | "4.0/6" | "4.0.0/6" | "4.0.0.0/6" => Some("4.0.0.0/6"),
            "8/5" | "8.0/5" | "8.0.0/5" | "8.0.0.0/5" => Some("8.0.0.0/5"),
            "16/4" | "16.0/4" | "16.0.0/4" | "16.0.0.0/4" => Some("16.0.0.0/4"),
            "32/3" | "32.0/3" | "32.0.0/3" | "32.0.0.0/3" => Some("32.0.0.0/3"),
            "64/2" | "64.0/2" | "64.0.0/2" | "64.0.0.0/2" => Some("64.0.0.0/2"),
            "128/1" | "128.0/1" | "128.0.0/1" | "128.0.0.0/1" => Some("128.0.0.0/1"),
            _ => None,
        }
    } else {
        let (addr_str, prefix_len) = dest.split_once('/')?;
        let addr: Ipv6Addr = addr_str.parse().ok()?;
        let segments = addr.segments();
        if segments[1..].iter().any(|&seg| seg != 0) {
            return None;
        }
        match (segments[0], prefix_len) {
            (0x0000, "1") => Some("::/1"),
            (0x0040, "10") => Some("40::/10"),
            (0x0080, "9") => Some("80::/9"),
            (0x0100, "8") => Some("100::/8"),
            (0x0200, "7") => Some("200::/7"),
            (0x0400, "6") => Some("400::/6"),
            (0x0800, "5") => Some("800::/5"),
            (0x1000, "4") => Some("1000::/4"),
            (0x2000, "3") => Some("2000::/3"),
            (0x4000, "2") => Some("4000::/2"),
            (0x8000, "1") => Some("8000::/1"),
            _ => None,
        }
    }
}

/// Parses `netstat -rnf inet` / `netstat -rnf inet6` rows for active non-scoped global capture
/// routes (the sub-range prefixes and legacy `/1` half-default routes). Skips headers, missing
/// `U` (`RTF_UP`), uppercase `I` (`RTF_IFSCOPE`), and any truncated tail. Lowercase `i`
/// (`RTF_IFREF`) is intentionally preserved.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_netstat_routes(
    output: &str,
    ipv6: bool,
    truncated: bool,
) -> Vec<MacRouteEntry> {
    let complete = if truncated {
        output.rsplit_once('\n').map_or("", |(prefix, _)| prefix)
    } else {
        output
    };
    let mut entries = Vec::new();
    for raw_line in complete.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split_whitespace();
        let (Some(dest), Some(_gateway), Some(flags), Some(netif)) =
            (cols.next(), cols.next(), cols.next(), cols.next())
        else {
            continue;
        };
        if dest.eq_ignore_ascii_case("Destination") || flags == "Flags" {
            continue;
        }
        if !flags.contains('U') || flags.contains('I') {
            continue;
        }
        let Some(prefix) = normalize_macos_capture_prefix(dest, ipv6) else {
            continue;
        };
        entries.push(MacRouteEntry {
            prefix,
            interface: netif.to_owned(),
        });
    }
    entries
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn find_macos_half_prefix_conflict(
    entries: &[MacRouteEntry],
    own_device: &str,
) -> Option<MacRouteConflict> {
    let first_iface = entries
        .iter()
        .find(|entry| entry.interface != own_device)?
        .interface
        .clone();
    let mut prefixes = Vec::new();
    for entry in entries {
        if entry.interface == first_iface && !prefixes.contains(&entry.prefix) {
            prefixes.push(entry.prefix);
        }
    }
    Some(MacRouteConflict {
        interface: first_iface,
        prefixes,
    })
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn inspect_macos_prefix_ownership(
    output: &str,
    ipv6: bool,
    truncated: bool,
    target_prefix: &str,
    own_device: &str,
) -> PrefixOwnership {
    let mut owned_by_self = false;
    for entry in parse_macos_netstat_routes(output, ipv6, truncated) {
        if entry.prefix != target_prefix {
            continue;
        }
        if entry.interface == own_device {
            owned_by_self = true;
        } else {
            return PrefixOwnership::OtherInterface(entry.interface);
        }
    }
    if owned_by_self {
        PrefixOwnership::OwnDevice
    } else {
        PrefixOwnership::None
    }
}

/// Apple's `/sbin/route` can emit socket errors (`File exists`, `Network is unreachable`, etc.)
/// to stdout/stderr while still exiting 0. Classify exit status and both streams together.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn classify_macos_route_add_output(
    output: &CommandOutput,
    expected_gateway: &str,
) -> RouteAddOutcome {
    let stdout_lower = output.stdout.to_ascii_lowercase();
    let stderr_lower = output.stderr.to_ascii_lowercase();
    if stdout_lower.contains("file exists") || stderr_lower.contains("file exists") {
        return RouteAddOutcome::FileExists;
    }
    const ROUTE_ERROR_MARKERS: &[&str] = &[
        "writing to routing socket",
        "not in table",
        "network is unreachable",
        "host is unreachable",
        "no such process",
        "permission denied",
        "operation not permitted",
        "bad address",
        "bad value",
        "invalid argument",
        "not found",
        "can't allocate",
        "cannot allocate",
        "entry exists",
    ];
    if ROUTE_ERROR_MARKERS
        .iter()
        .any(|marker| stdout_lower.contains(marker) || stderr_lower.contains(marker))
        || stderr_lower.contains("route:")
    {
        return RouteAddOutcome::WriteError;
    }
    if !output.success || !output.stderr.trim().is_empty() {
        return RouteAddOutcome::WriteError;
    }
    if output.stdout_truncated || output.stderr_truncated {
        return RouteAddOutcome::Ambiguous;
    }
    let trimmed = output.stdout.trim();
    let expected_suffix = format!(": gateway {expected_gateway}");
    if !trimmed.contains('\n')
        && trimmed.starts_with("add net ")
        && trimmed.ends_with(&expected_suffix)
    {
        RouteAddOutcome::VerifiedSuccess
    } else {
        RouteAddOutcome::Ambiguous
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn validate_macos_interface_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

#[cfg(target_os = "macos")]
pub(crate) fn validate_macos_gateway(gateway: &str, ipv6: bool) -> bool {
    if gateway.is_empty()
        || gateway.starts_with('-')
        || gateway.chars().any(char::is_whitespace)
        || gateway.chars().any(char::is_control)
    {
        return false;
    }
    if !ipv6 {
        gateway
            .parse::<Ipv4Addr>()
            .ok()
            .is_some_and(|ip| !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast())
    } else {
        let (addr_str, zone) = match gateway.split_once('%') {
            Some((addr, zone)) => (addr, Some(zone)),
            None => (gateway, None),
        };
        if let Some(zone) = zone
            && !validate_macos_interface_name(zone)
        {
            return false;
        }
        addr_str
            .parse::<Ipv6Addr>()
            .ok()
            .is_some_and(|ip| !ip.is_unspecified() && !ip.is_multicast())
    }
}

#[cfg(target_os = "macos")]
fn valid_uplink(interface: &str, gateway: &str, ipv6: bool) -> bool {
    !interface.starts_with("utun")
        && !interface.starts_with("lo")
        && validate_macos_interface_name(interface)
        && validate_macos_gateway(gateway, ipv6)
        && gateway
            .split_once('%')
            .is_none_or(|(_, zone)| zone == interface)
}

#[cfg(any(target_os = "macos", test))]
fn scoped_half_routes(output: &str, ipv6: bool) -> Vec<MacScopedRoute> {
    output
        .lines()
        .filter_map(|line| {
            let mut cols = line.split_whitespace();
            let prefix = normalize_macos_half_prefix(cols.next()?, ipv6)?;
            let gateway = cols.next()?;
            let flags = cols.next()?;
            let interface = cols.next()?;
            if !flags.contains('U') || !flags.contains('I') {
                return None;
            }
            Some(MacScopedRoute {
                prefix,
                gateway: gateway.into(),
                interface: interface.into(),
                ipv6,
            })
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_macos_scoped_route_args(action: &str, route: &MacScopedRoute) -> Vec<String> {
    vec![
        "-n".into(),
        action.into(),
        if route.ipv6 { "-inet6" } else { "-inet" }.into(),
        route.prefix.into(),
        route.gateway.clone(),
        "-ifscope".into(),
        route.interface.clone(),
    ]
}

#[cfg(target_os = "macos")]
fn read_macos_netstat(ipv6: bool, deadline: Instant) -> Option<CommandOutput> {
    let family = if ipv6 { "inet6" } else { "inet" };
    match run_fixed_output_until(
        "/usr/sbin/netstat",
        &["-rnf".into(), family.into()],
        deadline,
        MACOS_NETSTAT_MAX_BYTES,
    ) {
        Ok(out) if out.success => Some(out),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn recheck_macos_prefix_ownership(
    own_device: &str,
    canonical_prefix: &str,
    ipv6: bool,
    deadline: Instant,
) -> PrefixOwnership {
    let Some(out) = read_macos_netstat(ipv6, deadline) else {
        return PrefixOwnership::None;
    };
    inspect_macos_prefix_ownership(
        &out.stdout,
        ipv6,
        out.stdout_truncated,
        canonical_prefix,
        own_device,
    )
}

#[cfg(target_os = "macos")]
pub(super) fn add_macos_route(
    device: &str,
    route: &str,
    v6: bool,
    batch_deadline: Instant,
) -> Result<(), HelperFailure> {
    let output = run_fixed_output_until(
        "/sbin/route",
        &[
            "-n".into(),
            "add".into(),
            if v6 { "-inet6" } else { "-inet" }.into(),
            route.into(),
            "-interface".into(),
            device.into(),
        ],
        batch_deadline,
        MACOS_ROUTE_OUTPUT_MAX_BYTES,
    )?;
    match classify_macos_route_add_output(&output, device) {
        RouteAddOutcome::VerifiedSuccess => Ok(()),
        RouteAddOutcome::FileExists | RouteAddOutcome::WriteError => {
            if let Some(canonical) = normalize_macos_capture_prefix(route, v6)
                && let PrefixOwnership::OtherInterface(interface) =
                    recheck_macos_prefix_ownership(device, canonical, v6, batch_deadline)
            {
                return Err(MacRouteConflict {
                    interface,
                    prefixes: vec![canonical],
                }
                .to_helper_failure());
            }
            Err(HelperFailure::new(
                "tun_configure_failed",
                format!("/sbin/route add {route} failed"),
            ))
        }
        RouteAddOutcome::Ambiguous => {
            if let Some(canonical) = normalize_macos_capture_prefix(route, v6) {
                match recheck_macos_prefix_ownership(device, canonical, v6, batch_deadline) {
                    PrefixOwnership::OwnDevice => return Ok(()),
                    PrefixOwnership::OtherInterface(interface) => {
                        return Err(MacRouteConflict {
                            interface,
                            prefixes: vec![canonical],
                        }
                        .to_helper_failure());
                    }
                    PrefixOwnership::None => {}
                }
            }
            Err(HelperFailure::new(
                "tun_configure_failed",
                format!("/sbin/route add {route} could not be verified"),
            ))
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "route_journal.rs"]
mod journal;

#[cfg(any(target_os = "macos", test))]
trait RouteTable {
    fn record(&self, owned: &[MacScopedRoute]) -> Result<(), HelperFailure>;
    fn read(&mut self, ipv6: bool, deadline: Instant) -> Result<String, HelperFailure>;
    fn change(
        &mut self,
        action: &str,
        route: &MacScopedRoute,
        deadline: Instant,
    ) -> Result<CommandOutput, HelperFailure>;
}

#[cfg(target_os = "macos")]
struct SystemRoutes;

#[cfg(target_os = "macos")]
impl RouteTable for SystemRoutes {
    fn record(&self, owned: &[MacScopedRoute]) -> Result<(), HelperFailure> {
        journal::save(Path::new(journal::PATH), owned)
    }

    fn read(&mut self, ipv6: bool, deadline: Instant) -> Result<String, HelperFailure> {
        read_macos_netstat(ipv6, deadline)
            .filter(|out| !out.stdout_truncated)
            .map(|out| out.stdout)
            .ok_or_else(|| {
                HelperFailure::new(
                    "tun_configure_failed",
                    "Cannot read the complete macOS route table",
                )
            })
    }

    fn change(
        &mut self,
        action: &str,
        route: &MacScopedRoute,
        deadline: Instant,
    ) -> Result<CommandOutput, HelperFailure> {
        run_fixed_output_until(
            "/sbin/route",
            &build_macos_scoped_route_args(action, route),
            deadline,
            MACOS_ROUTE_OUTPUT_MAX_BYTES,
        )
    }
}

#[cfg(any(target_os = "macos", test))]
fn scoped_route_present(
    io: &mut impl RouteTable,
    route: &MacScopedRoute,
    deadline: Instant,
) -> Result<bool, HelperFailure> {
    let table = io.read(route.ipv6, deadline)?;
    Ok(scoped_half_routes(&table, route.ipv6).contains(route))
}

#[cfg(any(target_os = "macos", test))]
fn remove_scoped_route(
    io: &mut impl RouteTable,
    route: &MacScopedRoute,
    deadline: Instant,
) -> Result<(), HelperFailure> {
    // Darwin keys deletion by scoped destination and mask, not gateway.
    // A replacement with a different gateway must survive this lease.
    if !scoped_route_present(io, route, deadline)? {
        return Ok(());
    }
    io.change("delete", route, deadline)?;
    // route(8) can exit successfully even when its routing socket write failed.
    if scoped_route_present(io, route, deadline)? {
        return Err(HelperFailure::new(
            "tun_cleanup_failed",
            format!(
                "Scoped route {} on {} remains after deletion",
                route.prefix, route.interface
            ),
        ));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn remove_stale_routes(
    io: &mut impl RouteTable,
    owned: &mut Vec<MacScopedRoute>,
    desired: &[MacScopedRoute],
    deadline: Instant,
) -> Result<(), HelperFailure> {
    let mut failure = None;
    for i in (0..owned.len()).rev() {
        if desired.contains(&owned[i]) {
            continue;
        }
        match remove_scoped_route(io, &owned[i], deadline) {
            Ok(()) => {
                owned.remove(i);
                if let Err(err) = io.record(owned) {
                    failure.get_or_insert(err);
                }
            }
            Err(err) => {
                failure.get_or_insert(err);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, PartialEq)]
enum RoutePhase {
    Activate,
    Refresh,
}

/// Checks for conflicting global capture routes on other interfaces and verifies
/// that `device` retains all active sub-range capture routes across network changes.
/// Physical interfaces are never modified with `-ifscope` routes; any legacy scoped
/// routes left from earlier helper versions are drained first.
#[cfg(any(target_os = "macos", test))]
fn verify_capture_routes(
    io: &mut impl RouteTable,
    phase: RoutePhase,
    device: &str,
    ipv6: bool,
    owned_scoped: &mut Vec<MacScopedRoute>,
    deadline: Instant,
) -> Result<(), HelperFailure> {
    if !owned_scoped.is_empty() {
        remove_stale_routes(io, owned_scoped, &[], deadline)?;
    }
    let precheck = (Instant::now() + MACOS_PRECHECK_BUDGET).min(deadline);
    for family in [false, true] {
        if family && !ipv6 {
            continue;
        }
        let table = io.read(family, precheck)?;
        let global = parse_macos_netstat_routes(&table, family, false);
        if let Some(conflict) = find_macos_half_prefix_conflict(&global, device) {
            return Err(conflict.to_helper_failure());
        }
        if phase == RoutePhase::Refresh
            && !capture_prefixes(family).iter().all(|prefix| {
                global
                    .iter()
                    .any(|entry| entry.interface == device && entry.prefix == *prefix)
            })
        {
            return Err(HelperFailure::new(
                "tun_configure_failed",
                "TUN capture route missing after network change",
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn recover_scoped_routes(owned: &mut Vec<MacScopedRoute>) -> Result<(), HelperFailure> {
    recover_routes_from(&mut SystemRoutes, Path::new(journal::PATH), owned)
}

#[cfg(target_os = "macos")]
fn recover_routes_from(
    io: &mut impl RouteTable,
    path: &Path,
    owned: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    // A failed write can leave more recent ownership information in memory.
    // Otherwise retry the disk read before allowing a new lease to overwrite it.
    if owned.is_empty() {
        *owned = journal::load(path)?;
    }
    remove_stale_routes(io, owned, &[], Instant::now() + OPERATION_DEADLINE)
}

#[cfg(target_os = "macos")]
pub(super) fn refresh_scoped_routes(
    device: &str,
    ipv6: bool,
    owned: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    verify_capture_routes(
        &mut SystemRoutes,
        RoutePhase::Refresh,
        device,
        ipv6,
        owned,
        Instant::now() + OPERATION_DEADLINE,
    )
}

#[cfg(target_os = "macos")]
pub(super) fn activate(
    device: &str,
    ipv6: bool,
    owned: &mut Vec<(String, bool)>,
    owned_scoped: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    verify_capture_routes(
        &mut SystemRoutes,
        RoutePhase::Activate,
        device,
        ipv6,
        owned_scoped,
        batch_deadline,
    )?;

    for (route, v6) in MACOS_IPV4_CAPTURE_ROUTES
        .iter()
        .map(|&route| (route, false))
        .chain(
            ipv6.then(|| MACOS_IPV6_CAPTURE_ROUTES.iter().map(|&route| (route, true)))
                .into_iter()
                .flatten(),
        )
    {
        // Never issue blind per-prefix `route delete` on failure: `serve_with_timeout`
        // tears down this lease via `release_lease` (`ifconfig down` + closing our fd),
        // letting the kernel remove only routes owned by our utun device.
        add_macos_route(device, route, v6, batch_deadline)?;
        owned.push((route.into(), v6));
    }
    // A successful route command alone does not prove all prefixes survived.
    verify_capture_routes(
        &mut SystemRoutes,
        RoutePhase::Refresh,
        device,
        ipv6,
        owned_scoped,
        batch_deadline,
    )
}

#[cfg(target_os = "macos")]
pub(super) fn deactivate(
    device: &str,
    scoped_routes: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    // Stop capture even when a client still has a descriptor. Device teardown
    // removes interface-owned routes after the daemon/core close their copies.
    let down = run_fixed("/sbin/ifconfig", &[device.into(), "down".into()]);
    clear_scoped_routes(scoped_routes).and(down)
}

#[cfg(target_os = "macos")]
pub(super) fn clear_scoped_routes(routes: &mut Vec<MacScopedRoute>) -> Result<(), HelperFailure> {
    remove_stale_routes(
        &mut SystemRoutes,
        routes,
        &[],
        Instant::now() + OPERATION_DEADLINE,
    )
}
#[cfg(target_os = "linux")]
pub(super) fn activate(
    device: &str,
    ipv6: bool,
    owned: &mut Vec<(String, bool)>,
    _owned_scoped: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    for (route, v6) in [
        ("0.0.0.0/1", false),
        ("128.0.0.0/1", false),
        ("::/1", true),
        ("8000::/1", true),
    ] {
        if v6 && !ipv6 {
            continue;
        }
        let mut args = Vec::with_capacity(6);
        if v6 {
            args.push("-6".into());
        }
        args.extend([
            "route".into(),
            "add".into(),
            route.into(),
            "dev".into(),
            device.into(),
        ]);
        if let Err(error) = run_fixed_until("ip", &args, batch_deadline) {
            for (prev_route, prev_v6) in owned.drain(..) {
                let mut del_args = Vec::with_capacity(6);
                if prev_v6 {
                    del_args.push("-6".into());
                }
                del_args.extend([
                    "route".into(),
                    "del".into(),
                    prev_route,
                    "dev".into(),
                    device.into(),
                ]);
                let _ = run_fixed("ip", &del_args);
            }
            return Err(error);
        }
        owned.push((route.into(), v6));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn deactivate(
    device: &str,
    _scoped_routes: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    run_fixed(
        "ip",
        &[
            "link".into(),
            "set".into(),
            "dev".into(),
            device.into(),
            "down".into(),
        ],
    )
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn activate(
    _: &str,
    _: bool,
    _: &mut Vec<(String, bool)>,
    _: &mut Vec<MacScopedRoute>,
) -> Result<(), HelperFailure> {
    Err(HelperFailure::new(
        "tun_unsupported",
        "unsupported platform",
    ))
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn deactivate(_: &str, _: &mut Vec<MacScopedRoute>) -> Result<(), HelperFailure> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::fd::{AsFd, OwnedFd},
    };
    struct Fake {
        calls: Arc<Mutex<Vec<&'static str>>>,
        fd: Option<OwnedFd>,
        peer: UnixStream,
        fail: bool,
    }
    impl TunBackend for Fake {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn enable_tun(&mut self, config: &ValidatedTun) -> Result<String, HelperFailure> {
            assert!(config.routes.is_empty());
            assert!(config.ipv6, "IPv6 must reach the preparation stage");
            assert_eq!(config.netmask.to_string(), "255.255.255.252");
            self.calls.lock().unwrap().push("prepare");
            Ok("utun7".into())
        }
        fn descriptor(&self, _: &str) -> Result<OwnedFd, HelperFailure> {
            Ok(self
                .fd
                .as_ref()
                .unwrap()
                .as_fd()
                .try_clone_to_owned()
                .unwrap())
        }
        fn activate(&mut self, _: &str, ipv6: bool) -> Result<(), HelperFailure> {
            assert!(ipv6);
            self.calls.lock().unwrap().push("activate");
            if self.fail {
                Err(HelperFailure::new("injected", "route failure"))
            } else {
                Ok(())
            }
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), HelperFailure> {
            self.fd.take();
            // The client must close its descriptor before requesting explicit cleanup.
            let mut byte = [0];
            assert_eq!(self.peer.read(&mut byte).unwrap(), 0);
            self.calls.lock().unwrap().push("release");
            Ok(())
        }
    }
    fn response(stream: &mut UnixStream) -> HelperResponse {
        let mut line = String::new();
        BufReader::with_capacity(1, stream)
            .read_line(&mut line)
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }
    #[test]
    fn lease_waits_for_readiness_and_cleans_on_release_eof_and_activation_failure() {
        for scenario in ["release", "eof", "abort", "failure"] {
            let calls = Arc::new(Mutex::new(vec![]));
            let (source, peer) = UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let tun = shared_tun_backend(Fake {
                calls: calls.clone(),
                fd: Some(source.into()),
                peer,
                fail: scenario == "failure",
            });
            let (mut client, server) = UnixStream::pair().unwrap();
            let worker = std::thread::spawn(move || serve(server, &tun, true));
            let fd = verge_helper_protocol::descriptor::receive(&client)
                .unwrap()
                .unwrap();
            assert!(matches!(
                response(&mut client),
                HelperResponse::TunEnabled { .. }
            ));
            assert_eq!(*calls.lock().unwrap(), ["prepare"]);
            // Drop before a failure response allows helper cleanup to prove ownership.
            drop(fd);
            if scenario == "abort" {
                client.write_all(b"Q").unwrap();
            } else {
                client.write_all(b"R").unwrap();
                let ack = response(&mut client);
                assert_eq!(
                    matches!(ack, HelperResponse::Error { .. }),
                    scenario == "failure"
                );
                if scenario == "release" {
                    client.write_all(b"Q").unwrap();
                }
            }
            if scenario == "eof" {
                drop(client);
            } else {
                assert_eq!(response(&mut client), HelperResponse::TunDisabled);
            }
            worker.join().unwrap().unwrap();
            let expected = if scenario == "abort" {
                vec!["prepare", "release"]
            } else {
                vec!["prepare", "activate", "release"]
            };
            assert_eq!(*calls.lock().unwrap(), expected);
        }
    }

    struct LeaseScopedFake {
        active: Option<(u64, String, OwnedFd)>,
        events: Arc<Mutex<Vec<String>>>,
    }

    impl TunBackend for LeaseScopedFake {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn enable_tun(&mut self, _: &ValidatedTun) -> Result<String, HelperFailure> {
            unreachable!("lease path must call create_lease")
        }
        fn create_lease(
            &mut self,
            lease_id: u64,
            _: &ValidatedTun,
        ) -> Result<String, HelperFailure> {
            if self.active.is_some() {
                return Err(HelperFailure::new("tun_conflict", "already active"));
            }
            let (source, _peer) = UnixStream::pair().unwrap();
            self.active = Some((lease_id, "utun7".into(), source.into()));
            self.events
                .lock()
                .unwrap()
                .push(format!("create:{lease_id}"));
            Ok("utun7".into())
        }
        fn lease_descriptor(&self, lease_id: u64, device: &str) -> Result<OwnedFd, HelperFailure> {
            match &self.active {
                Some((owner, name, fd)) if *owner == lease_id && name == device => {
                    Ok(fd.as_fd().try_clone_to_owned().unwrap())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn activate_lease(
            &mut self,
            lease_id: u64,
            device: &str,
            _: bool,
        ) -> Result<(), HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.events
                        .lock()
                        .unwrap()
                        .push(format!("activate:{lease_id}"));
                    Ok(())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn lease_dns_session(
            &self,
            lease_id: u64,
            device: &str,
        ) -> Result<Box<dyn std::any::Any>, HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.events.lock().unwrap().push(format!("dns:{lease_id}"));
                    Ok(Box::new(()))
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn release_lease(&mut self, lease_id: u64, device: &str) -> Result<(), HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.active = None;
                    self.events
                        .lock()
                        .unwrap()
                        .push(format!("release:{lease_id}"));
                    Ok(())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), HelperFailure> {
            self.active = None;
            self.events.lock().unwrap().push("disable_all".into());
            Ok(())
        }
    }

    #[test]
    fn stale_lease_cannot_activate_or_release_reused_utun_device() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let tun = shared_tun_backend(LeaseScopedFake {
            active: None,
            events: events.clone(),
        });

        let (mut client1, server1) = UnixStream::pair().unwrap();
        let tun1 = tun.clone();
        let worker1 = std::thread::spawn(move || serve(server1, &tun1, false));
        let fd1 = verge_helper_protocol::descriptor::receive(&client1)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client1),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );

        // Simulate external teardown and a new lease acquiring the same utun7 name.
        lock_tun(&tun).disable_tun(None).unwrap();

        let (mut client2, server2) = UnixStream::pair().unwrap();
        let tun2 = tun.clone();
        let worker2 = std::thread::spawn(move || serve(server2, &tun2, false));
        let fd2 = verge_helper_protocol::descriptor::receive(&client2)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client2),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );

        // Stale lease 1 tries to activate and then exits: must fail and must NOT touch lease 2.
        drop(fd1);
        client1.write_all(b"R").unwrap();
        assert!(matches!(
            response(&mut client1),
            HelperResponse::Error { code, .. } if code == "tun_not_managed"
        ));
        assert!(matches!(
            response(&mut client1),
            HelperResponse::Error { code, .. } if code == "tun_not_managed"
        ));
        worker1.join().unwrap().unwrap();

        // Lease 2 is still intact and can activate and release cleanly.
        client2.write_all(b"R").unwrap();
        assert_eq!(
            response(&mut client2),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );
        drop(fd2);
        client2.write_all(b"Q").unwrap();
        assert_eq!(response(&mut client2), HelperResponse::TunDisabled);
        worker2.join().unwrap().unwrap();

        let recorded = events.lock().unwrap().clone();
        assert_eq!(recorded.len(), 6);
        assert!(recorded[0].starts_with("create:"));
        assert_eq!(recorded[1], "disable_all");
        assert!(recorded[2].starts_with("create:"));
        assert_ne!(recorded[0], recorded[2]);
        let second_id = recorded[2].strip_prefix("create:").unwrap();
        assert_eq!(recorded[3], format!("activate:{second_id}"));
        assert_eq!(recorded[4], format!("dns:{second_id}"));
        assert_eq!(recorded[5], format!("release:{second_id}"));
    }

    #[test]
    fn lease_activation_hits_bounded_lock_timeout_when_backend_lock_is_contended() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let tun = shared_tun_backend(LeaseScopedFake {
            active: None,
            events,
        });
        let (mut client, server) = UnixStream::pair().unwrap();
        let tun_worker = tun.clone();
        let worker = std::thread::spawn(move || {
            serve_with_timeout(server, &tun_worker, false, Duration::from_millis(120))
        });
        let fd = verge_helper_protocol::descriptor::receive(&client)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );
        let held_guard = tun.lock().unwrap();
        drop(fd);
        client.write_all(b"R").unwrap();
        assert!(matches!(
            response(&mut client),
            HelperResponse::Error { code, .. } if code == "request_timeout"
        ));
        drop(held_guard);
        assert_eq!(response(&mut client), HelperResponse::TunDisabled);
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn macos_capture_keeps_default_lookups_free_and_covers_nat64() {
        for prefix in MACOS_IPV4_CAPTURE_ROUTES {
            assert_eq!(normalize_macos_capture_prefix(prefix, false), Some(prefix));
            assert!(!prefix.starts_with("0."));
        }
        let covered = |addr: Ipv6Addr| {
            MACOS_IPV6_CAPTURE_ROUTES.iter().any(|prefix| {
                let (network, len) = prefix.split_once('/').unwrap();
                let shift = 128 - len.parse::<u32>().unwrap();
                u128::from(addr) >> shift
                    == u128::from(network.parse::<Ipv6Addr>().unwrap()) >> shift
            })
        };
        assert!(!covered(Ipv6Addr::UNSPECIFIED));
        assert!(!covered(Ipv6Addr::LOCALHOST));
        for ip in [
            "64:ff9b::c000:201",
            "64:ff9b:1::1",
            "2001:db8::1",
            "fd00::1",
        ] {
            assert!(covered(ip.parse().unwrap()), "{ip}");
        }
        for prefix in MACOS_IPV6_CAPTURE_ROUTES {
            assert_eq!(normalize_macos_capture_prefix(prefix, true), Some(prefix));
        }
    }

    #[test]
    fn macos_capture_prefix_normalization_handles_apple_classful_shorthands_and_ipv6() {
        assert_eq!(normalize_macos_half_prefix("0/1", false), Some("0.0.0.0/1"));
        assert_eq!(
            normalize_macos_half_prefix("128.0/1", false),
            Some("128.0.0.0/1")
        );
        assert_eq!(normalize_macos_half_prefix("2/7", false), None);
        assert_eq!(normalize_macos_half_prefix("::/1", true), Some("::/1"));
        assert_eq!(
            normalize_macos_half_prefix("8000:0::/1", true),
            Some("8000::/1")
        );
        assert_eq!(normalize_macos_half_prefix("2000::/3", true), None);

        for (raw, expected) in [
            ("0/1", "0.0.0.0/1"),
            ("1", "1.0.0.0/8"),
            ("1/8", "1.0.0.0/8"),
            ("1.0/8", "1.0.0.0/8"),
            ("1.0.0/8", "1.0.0.0/8"),
            ("1.0.0.0/8", "1.0.0.0/8"),
            ("2/7", "2.0.0.0/7"),
            ("2.0.0.0/7", "2.0.0.0/7"),
            ("4/6", "4.0.0.0/6"),
            ("4.0.0.0/6", "4.0.0.0/6"),
            ("8/5", "8.0.0.0/5"),
            ("8.0.0.0/5", "8.0.0.0/5"),
            ("16/4", "16.0.0.0/4"),
            ("16.0.0.0/4", "16.0.0.0/4"),
            ("32/3", "32.0.0.0/3"),
            ("32.0.0.0/3", "32.0.0.0/3"),
            ("64/2", "64.0.0.0/2"),
            ("64.0.0.0/2", "64.0.0.0/2"),
            ("128/1", "128.0.0.0/1"),
            ("128.0/1", "128.0.0.0/1"),
            ("128.0.0.0/1", "128.0.0.0/1"),
        ] {
            assert_eq!(normalize_macos_capture_prefix(raw, false), Some(expected));
        }
        for ignored in [
            "default",
            "0.0.0.0/0",
            "10.0.0.0/8",
            "127",
            "192.168.100/24",
            "192.168.1/24",
        ] {
            assert_eq!(normalize_macos_capture_prefix(ignored, false), None);
        }

        for (raw, expected) in [
            ("::/1", "::/1"),
            ("100::/8", "100::/8"),
            ("100:0::/8", "100::/8"),
            ("200::/7", "200::/7"),
            ("400::/6", "400::/6"),
            ("800::/5", "800::/5"),
            ("1000::/4", "1000::/4"),
            ("2000::/3", "2000::/3"),
            ("2000:0:0::/3", "2000::/3"),
            ("4000::/2", "4000::/2"),
            ("8000::/1", "8000::/1"),
            ("8000:0::/1", "8000::/1"),
        ] {
            assert_eq!(normalize_macos_capture_prefix(raw, true), Some(expected));
        }
        for ignored in ["default", "::/0", "fe80::/64", "fd00::/8", "0/1"] {
            assert_eq!(normalize_macos_capture_prefix(ignored, true), None);
        }
    }

    #[test]
    fn macos_netstat_parser_respects_flags_own_device_truncation_and_split_tunnels() {
        // Scoped `I` (RTF_IFSCOPE) routes must be ignored, while lowercase `i` (RTF_IFREF)
        // non-scoped capture routes must be kept. Own lease device must be skipped by exact name.
        let v4_table = "Routing tables

Internet:
Destination        Gateway            Flags               Netif Expire
default            192.168.1.1        UGScg                 en0
default            link#20            UCSIg               utun3
default            link#21            UGScg               utun4
0/1                link#20            UCSIg               utun3
1                  link#22            UCS                 utun7
128.0/1            link#22            UCS                 utun7
10/8               link#21            UCS                 utun4
100.64/10          link#21            UCS                 utun4
172.16/12          link#21            UCS                 utun4
192.168.1/24       link#4             UCS                   en0
0/1                link#23            CS                  utun5
";
        let entries = parse_macos_netstat_routes(v4_table, false, false);
        assert_eq!(
            entries,
            vec![
                MacRouteEntry {
                    prefix: "1.0.0.0/8",
                    interface: "utun7".into(),
                },
                MacRouteEntry {
                    prefix: "128.0.0.0/1",
                    interface: "utun7".into(),
                },
            ]
        );
        // Own device (`utun7`) is skipped -> split-tunnel + non-scoped utun default alone allowed.
        assert_eq!(find_macos_half_prefix_conflict(&entries, "utun7"), None);
        // Exact match only: `utun70` is NOT `utun7`.
        assert_eq!(
            find_macos_half_prefix_conflict(&entries, "utun70"),
            Some(MacRouteConflict {
                interface: "utun7".into(),
                prefixes: vec!["1.0.0.0/8", "128.0.0.0/1"],
            })
        );

        // Lowercase `i` (IFREF) on non-scoped capture route is kept and detected as conflict.
        let lowercase_i_table =
            "Destination        Gateway            Flags               Netif Expire
0/1                link#21            UCSi                utun4
128.0/1            link#21            UCSi                utun4
";
        let entries = parse_macos_netstat_routes(lowercase_i_table, false, false);
        let conflict = find_macos_half_prefix_conflict(&entries, "utun7").unwrap();
        assert_eq!(
            conflict,
            MacRouteConflict {
                interface: "utun4".into(),
                prefixes: vec!["0.0.0.0/1", "128.0.0.0/1"],
            }
        );
        let failure = conflict.to_helper_failure();
        assert_eq!(failure.code, TUN_ROUTE_CONFLICT_CODE);
        assert_eq!(
            failure.message,
            "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1,128.0.0.0/1"
        );

        // Truncated final line is ignored even if it resembles a conflicting capture row.
        let truncated_table =
            "Destination        Gateway            Flags               Netif Expire
default            192.168.1.1        UGScg                 en0
0/1                link#21            UCS                 utun4";
        assert!(parse_macos_netstat_routes(truncated_table, false, true).is_empty());
        assert_eq!(
            parse_macos_netstat_routes(truncated_table, false, false).len(),
            1
        );
    }

    #[test]
    fn macos_netstat_parser_handles_mixed_real_table_for_v4_and_v6() {
        let mixed_v4 = "Routing tables

Internet:
Destination        Gateway            Flags               Netif Expire
default            192.0.2.1          UGScg                 en0
default            link#25            UCSIg               utun5
1                  link#25            UCS                 utun5
2/7                link#25            UCS                 utun5
4/6                link#25            UCS                 utun5
8/5                link#25            UCS                 utun5
16/4               link#25            UCS                 utun5
32/3               link#25            UCS                 utun5
64/2               link#25            UCS                 utun5
128.0/1            link#25            UCS                 utun5
";
        let mixed_v6 = "Routing tables

Internet6:
Destination                             Gateway                         Flags               Netif Expire
default                                 fe80::1%en0                     UGcg                  en0
default                                 fe80::2%utun5                   UGcIg               utun5
2000::/3                                link#25                         UCS                 utun5
4000::/2                                link#25                         UCS                 utun5
8000::/1                                link#25                         UCS                 utun5
";
        let v4_entries = parse_macos_netstat_routes(mixed_v4, false, false);
        let v6_entries = parse_macos_netstat_routes(mixed_v6, true, false);

        assert_eq!(
            find_macos_half_prefix_conflict(&v4_entries, "utun9"),
            Some(MacRouteConflict {
                interface: "utun5".into(),
                prefixes: vec![
                    "1.0.0.0/8",
                    "2.0.0.0/7",
                    "4.0.0.0/6",
                    "8.0.0.0/5",
                    "16.0.0.0/4",
                    "32.0.0.0/3",
                    "64.0.0.0/2",
                    "128.0.0.0/1",
                ],
            })
        );
        assert_eq!(
            find_macos_half_prefix_conflict(&v6_entries, "utun9"),
            Some(MacRouteConflict {
                interface: "utun5".into(),
                prefixes: vec!["2000::/3", "4000::/2", "8000::/1"],
            })
        );

        let mut combined = v4_entries;
        combined.extend(v6_entries);
        assert_eq!(
            find_macos_half_prefix_conflict(&combined, "utun9")
                .unwrap()
                .to_helper_failure()
                .message,
            "TUN_ROUTE_CONFLICT:utun5:1.0.0.0/8,2.0.0.0/7,4.0.0.0/6,8.0.0.0/5,16.0.0.0/4,32.0.0.0/3,64.0.0.0/2,128.0.0.0/1,2000::/3,4000::/2,8000::/1"
        );

        // Private / split-tunnel prefixes + scoped defaults alone -> allowed.
        let split_only_v4 = "Destination        Gateway            Flags               Netif Expire
default            192.0.2.1          UGScg                 en0
default            link#25            UCSIg               utun5
10/8               link#25            UCS                 utun5
100.64/10          link#25            UCS                 utun5
";
        let split_only_v6 = "Destination                             Gateway                         Flags               Netif Expire
default                                 fe80::1%en0                     UGcg                  en0
default                                 fe80::2%utun5                   UGcIg               utun5
fd7a:115c:a1e0::/48                     link#25                         UCS                 utun5
";
        assert!(parse_macos_netstat_routes(split_only_v4, false, false).is_empty());
        assert!(parse_macos_netstat_routes(split_only_v6, true, false).is_empty());
    }

    #[test]
    fn macos_route_add_classifier_catches_exit_zero_socket_errors_and_ambiguity() {
        let ok_v4 = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0/1: gateway utun7\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&ok_v4, "utun7"),
            RouteAddOutcome::VerifiedSuccess
        );

        let ok_v6 = CommandOutput {
            success: true,
            stdout: "add net 8000::: gateway utun7\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&ok_v6, "utun7"),
            RouteAddOutcome::VerifiedSuccess
        );

        // Apple `route` can exit 0 while reporting File exists on stdout and/or stderr.
        let exit0_eexist_stdout = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0: gateway utun7: File exists\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&exit0_eexist_stdout, "utun7"),
            RouteAddOutcome::FileExists
        );

        let exit0_eexist_stderr = CommandOutput {
            success: true,
            stdout: String::new(),
            stderr: "route: writing to routing socket: File exists\n".into(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&exit0_eexist_stderr, "utun7"),
            RouteAddOutcome::FileExists
        );

        let exit0_socket_err = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0: gateway utun7: Network is unreachable\n".into(),
            stderr: "route: writing to routing socket: Network is unreachable\n".into(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&exit0_socket_err, "utun7"),
            RouteAddOutcome::WriteError
        );

        let exit0_not_in_table = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0: gateway utun7: not in table\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&exit0_not_in_table, "utun7"),
            RouteAddOutcome::WriteError
        );

        let nonzero = CommandOutput {
            success: false,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&nonzero, "utun7"),
            RouteAddOutcome::WriteError
        );

        let truncated_ok = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0/1: gateway utun7\n".into(),
            stderr: String::new(),
            stdout_truncated: true,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&truncated_ok, "utun7"),
            RouteAddOutcome::Ambiguous
        );

        let unexpected_stdout = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0/1: gateway utun7: unexpected suffix\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&unexpected_stdout, "utun7"),
            RouteAddOutcome::Ambiguous
        );
    }

    #[test]
    fn macos_prefix_ownership_recheck_distinguishes_self_other_and_scoped_rows() {
        let table = "Destination        Gateway            Flags               Netif Expire
0/1                link#20            UCSIg               utun3
0/1                link#22            UCS                 utun7
128.0/1            link#24            UCS                 utun4
";
        assert_eq!(
            inspect_macos_prefix_ownership(table, false, false, "0.0.0.0/1", "utun7"),
            PrefixOwnership::OwnDevice
        );
        assert_eq!(
            inspect_macos_prefix_ownership(table, false, false, "128.0.0.0/1", "utun7"),
            PrefixOwnership::OtherInterface("utun4".into())
        );
        assert_eq!(
            inspect_macos_prefix_ownership(table, false, false, "0.0.0.0/1", "utun9"),
            PrefixOwnership::OtherInterface("utun7".into())
        );
        assert_eq!(
            inspect_macos_prefix_ownership(table, false, false, "::/1", "utun7"),
            PrefixOwnership::None
        );
    }

    #[test]
    fn lease_serve_surfaces_route_conflict_and_releases_own_lease_cleanly() {
        struct ConflictFake {
            calls: Arc<Mutex<Vec<&'static str>>>,
            fd: Option<OwnedFd>,
            peer: UnixStream,
        }
        impl TunBackend for ConflictFake {
            fn tun_lifecycle_supported(&self) -> bool {
                true
            }
            fn tun_fd_lease_supported(&self) -> bool {
                true
            }
            fn enable_tun(&mut self, _: &ValidatedTun) -> Result<String, HelperFailure> {
                self.calls.lock().unwrap().push("prepare");
                Ok("utun7".into())
            }
            fn descriptor(&self, _: &str) -> Result<OwnedFd, HelperFailure> {
                Ok(self
                    .fd
                    .as_ref()
                    .unwrap()
                    .as_fd()
                    .try_clone_to_owned()
                    .unwrap())
            }
            fn activate(&mut self, _: &str, _: bool) -> Result<(), HelperFailure> {
                self.calls.lock().unwrap().push("activate");
                Err(MacRouteConflict {
                    interface: "utun4".into(),
                    prefixes: vec!["0.0.0.0/1", "128.0.0.0/1"],
                }
                .to_helper_failure())
            }
            fn disable_tun(&mut self, _: Option<&str>) -> Result<(), HelperFailure> {
                self.fd.take();
                let mut byte = [0];
                assert_eq!(self.peer.read(&mut byte).unwrap(), 0);
                self.calls.lock().unwrap().push("release");
                Ok(())
            }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let (source, peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let tun = shared_tun_backend(ConflictFake {
            calls: calls.clone(),
            fd: Some(source.into()),
            peer,
        });
        let (mut client, server) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || serve(server, &tun, false));
        let fd = verge_helper_protocol::descriptor::receive(&client)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );
        drop(fd);
        client.write_all(b"R").unwrap();
        assert_eq!(
            response(&mut client),
            HelperResponse::Error {
                code: TUN_ROUTE_CONFLICT_CODE.into(),
                message: "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1,128.0.0.0/1".into(),
            }
        );
        assert_eq!(response(&mut client), HelperResponse::TunDisabled);
        worker.join().unwrap().unwrap();
        assert_eq!(*calls.lock().unwrap(), ["prepare", "activate", "release"]);
    }

    #[derive(Default)]
    struct MockRoutes {
        #[cfg(target_os = "macos")]
        journal: Option<std::path::PathBuf>,
        rows: Vec<MacScopedRoute>,
        refuse_delete: bool,
        global_v4: &'static str,
        global_v6: &'static str,
        adds: usize,
        deletes: usize,
    }

    impl MockRoutes {
        fn verify(
            &mut self,
            phase: RoutePhase,
            ipv6: bool,
            owned_scoped: &mut Vec<MacScopedRoute>,
        ) -> Result<(), HelperFailure> {
            verify_capture_routes(
                self,
                phase,
                "utun7",
                ipv6,
                owned_scoped,
                Instant::now() + OPERATION_DEADLINE,
            )
        }
    }

    impl RouteTable for MockRoutes {
        fn record(&self, _owned: &[MacScopedRoute]) -> Result<(), HelperFailure> {
            #[cfg(target_os = "macos")]
            if let Some(path) = &self.journal {
                return journal::save(path, _owned);
            }
            Ok(())
        }

        fn read(&mut self, ipv6: bool, _: Instant) -> Result<String, HelperFailure> {
            use std::fmt::Write as _;
            let mut table = if ipv6 {
                self.global_v6.to_owned()
            } else {
                self.global_v4.to_owned()
            };
            for row in &self.rows {
                if row.ipv6 == ipv6 {
                    writeln!(
                        table,
                        "{} {} UGScI {}",
                        row.prefix, row.gateway, row.interface
                    )
                    .unwrap();
                }
            }
            Ok(table)
        }

        fn change(
            &mut self,
            action: &str,
            route: &MacScopedRoute,
            _: Instant,
        ) -> Result<CommandOutput, HelperFailure> {
            let mut result = CommandOutput {
                success: true,
                stdout: String::new(),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
            };
            if action == "delete" {
                self.deletes += 1;
                if self.refuse_delete {
                    result.stderr = "route: writing to routing socket: permission denied".into();
                } else {
                    self.rows.retain(|row| {
                        row.prefix != route.prefix || row.interface != route.interface
                    });
                }
            } else {
                self.adds += 1;
            }
            Ok(result)
        }
    }

    #[test]
    fn capture_verification_never_writes_physical_scoped_routes_and_allows_offline_start() {
        // Activation succeeds even with no physical default gateway and adds zero -ifscope routes.
        let mut table = MockRoutes::default();
        let mut owned_scoped = Vec::new();
        table
            .verify(RoutePhase::Activate, true, &mut owned_scoped)
            .unwrap();
        assert_eq!(table.adds, 0);
        assert_eq!(table.deletes, 0);
        assert!(owned_scoped.is_empty());

        // Conflicting global capture routes on another interface are rejected across both families.
        for (ipv6, v4, v6, expected_msg) in [
            (
                false,
                "0/1 link#21 UCS utun4\n",
                "",
                "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1",
            ),
            (
                false,
                "1 link#21 UCS utun4\n",
                "",
                "TUN_ROUTE_CONFLICT:utun4:1.0.0.0/8",
            ),
            (
                false,
                "128.0/1 link#21 UCS utun4\n",
                "",
                "TUN_ROUTE_CONFLICT:utun4:128.0.0.0/1",
            ),
            (
                true,
                "",
                "2000::/3 link#21 UCS utun4\n",
                "TUN_ROUTE_CONFLICT:utun4:2000::/3",
            ),
        ] {
            table.global_v4 = v4;
            table.global_v6 = v6;
            let err = table
                .verify(RoutePhase::Activate, ipv6, &mut owned_scoped)
                .unwrap_err();
            assert_eq!(err.code, TUN_ROUTE_CONFLICT_CODE);
            assert_eq!(err.message, expected_msg);
        }
    }

    #[test]
    fn capture_refresh_verifies_all_subranges_and_detects_missing_routes() {
        let all_v4 = "default 192.0.2.1 UGScg en1
1 link#7 USc utun7
2/7 link#7 USc utun7
4/6 link#7 USc utun7
8/5 link#7 USc utun7
16/4 link#7 USc utun7
32/3 link#7 USc utun7
64/2 link#7 USc utun7
128.0/1 link#7 USc utun7
";
        let all_v6 = "default fe80::1%en1 UGcg en1
40::/10 link#7 USc utun7
80::/9 link#7 USc utun7
100::/8 link#7 USc utun7
200::/7 link#7 USc utun7
400::/6 link#7 USc utun7
800::/5 link#7 USc utun7
1000::/4 link#7 USc utun7
2000::/3 link#7 USc utun7
4000::/2 link#7 USc utun7
8000::/1 link#7 USc utun7
";
        let mut table = MockRoutes {
            global_v4: all_v4,
            global_v6: all_v6,
            ..Default::default()
        };
        let mut owned_scoped = Vec::new();
        table
            .verify(RoutePhase::Refresh, true, &mut owned_scoped)
            .unwrap();
        assert_eq!(table.adds, 0);
        assert_eq!(table.deletes, 0);

        // Dropping even one IPv4 capture subrange triggers recovery.
        table.global_v4 = "default 192.0.2.1 UGScg en1
1 link#7 USc utun7
2/7 link#7 USc utun7
4/6 link#7 USc utun7
8/5 link#7 USc utun7
16/4 link#7 USc utun7
32/3 link#7 USc utun7
128.0/1 link#7 USc utun7
";
        let err = table
            .verify(RoutePhase::Refresh, true, &mut owned_scoped)
            .unwrap_err();
        assert_eq!(err.code, "tun_configure_failed");
        assert_eq!(
            err.message,
            "TUN capture route missing after network change"
        );

        // Dropping one IPv6 capture subrange triggers recovery when IPv6 is enabled.
        table.global_v4 = all_v4;
        table.global_v6 = "default fe80::1%en1 UGcg en1
200::/7 link#7 USc utun7
400::/6 link#7 USc utun7
800::/5 link#7 USc utun7
1000::/4 link#7 USc utun7
2000::/3 link#7 USc utun7
4000::/2 link#7 USc utun7
8000::/1 link#7 USc utun7
";
        let err = table
            .verify(RoutePhase::Refresh, true, &mut owned_scoped)
            .unwrap_err();
        assert_eq!(err.code, "tun_configure_failed");
        assert_eq!(
            err.message,
            "TUN capture route missing after network change"
        );

        // With IPv6 disabled, only the 8 IPv4 capture routes are required.
        table
            .verify(RoutePhase::Refresh, false, &mut owned_scoped)
            .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn invalid_route_record_blocks_new_leases_until_retry_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("routes.json");
        let legacy = vec![
            MacScopedRoute {
                prefix: "0.0.0.0/1",
                gateway: "192.0.2.1".into(),
                interface: "en0".into(),
                ipv6: false,
            },
            MacScopedRoute {
                prefix: "128.0.0.0/1",
                gateway: "192.0.2.1".into(),
                interface: "en0".into(),
                ipv6: false,
            },
        ];
        journal::save(&path, &legacy).unwrap();
        let mut table = MockRoutes {
            journal: Some(path.clone()),
            rows: legacy,
            ..Default::default()
        };
        let record = fs::read(&path).unwrap();
        fs::write(&path, b"broken").unwrap();
        let mut owned = Vec::new();
        for _ in 0..2 {
            assert!(recover_routes_from(&mut table, &path, &mut owned).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"broken");
            assert_eq!(table.deletes, 0);
        }
        fs::write(&path, record).unwrap();
        recover_routes_from(&mut table, &path, &mut owned).unwrap();
        assert!(!path.exists());
        assert_eq!(table.deletes, 2);
        assert!(table.rows.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn restarted_helper_reclaims_only_its_own_unchanged_legacy_routes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("routes.json");
        let legacy = vec![
            MacScopedRoute {
                prefix: "0.0.0.0/1",
                gateway: "192.0.2.1".into(),
                interface: "en0".into(),
                ipv6: false,
            },
            MacScopedRoute {
                prefix: "128.0.0.0/1",
                gateway: "192.0.2.1".into(),
                interface: "en0".into(),
                ipv6: false,
            },
        ];
        journal::save(&path, &legacy).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A different service replaced one of the legacy routes while the helper was down.
        let mut table = MockRoutes {
            journal: Some(path.clone()),
            rows: vec![
                legacy[0].clone(),
                MacScopedRoute {
                    gateway: "192.0.2.2".into(),
                    ..legacy[1].clone()
                },
            ],
            refuse_delete: true,
            ..Default::default()
        };
        let deadline = Instant::now() + OPERATION_DEADLINE;
        let mut recovered = journal::load(&path).unwrap();
        assert_eq!(recovered.len(), 2);
        assert!(remove_stale_routes(&mut table, &mut recovered, &[], deadline).is_err());
        table.refuse_delete = false;
        let mut retry = journal::load(&path).unwrap();
        assert_eq!(retry.len(), 1);
        remove_stale_routes(&mut table, &mut retry, &[], deadline).unwrap();
        assert!(!path.exists());
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].gateway, "192.0.2.2");
    }

    #[test]
    fn macos_scoped_route_add_classifier_and_arg_builder() {
        let ok_v4 = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0: gateway 192.0.2.1\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&ok_v4, "192.0.2.1"),
            RouteAddOutcome::VerifiedSuccess
        );
        assert_eq!(
            classify_macos_route_add_output(&ok_v4, "198.51.100.1"),
            RouteAddOutcome::Ambiguous
        );

        let ok_v6 = CommandOutput {
            success: true,
            stdout: "add net 8000::: gateway fe80::2%en1\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&ok_v6, "fe80::2%en1"),
            RouteAddOutcome::VerifiedSuccess
        );

        let eexist = CommandOutput {
            success: true,
            stdout: String::new(),
            stderr: "route: writing to routing socket: File exists\n".into(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&eexist, "192.0.2.1"),
            RouteAddOutcome::FileExists
        );

        let unreachable = CommandOutput {
            success: true,
            stdout: "add net 0.0.0.0: gateway 192.0.2.1: Network is unreachable\n".into(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&unreachable, "192.0.2.1"),
            RouteAddOutcome::WriteError
        );

        let not_in_table = CommandOutput {
            success: false,
            stdout: String::new(),
            stderr: "route: writing to routing socket: not in table\n".into(),
            stdout_truncated: false,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&not_in_table, "192.0.2.1"),
            RouteAddOutcome::WriteError
        );

        let truncated = CommandOutput {
            success: true,
            stdout: "add net 128.0.0.0: gateway 192.0.2.1\n".into(),
            stderr: String::new(),
            stdout_truncated: true,
            stderr_truncated: false,
        };
        assert_eq!(
            classify_macos_route_add_output(&truncated, "192.0.2.1"),
            RouteAddOutcome::Ambiguous
        );

        let v4_route = MacScopedRoute {
            prefix: "0.0.0.0/1",
            gateway: "192.0.2.1".into(),
            interface: "en1".into(),
            ipv6: false,
        };
        assert_eq!(
            build_macos_scoped_route_args("add", &v4_route),
            [
                "-n",
                "add",
                "-inet",
                "0.0.0.0/1",
                "192.0.2.1",
                "-ifscope",
                "en1"
            ]
        );
        let v6_route = MacScopedRoute {
            prefix: "8000::/1",
            gateway: "fe80::2%en1".into(),
            interface: "en1".into(),
            ipv6: true,
        };
        assert_eq!(
            build_macos_scoped_route_args("delete", &v6_route),
            [
                "-n",
                "delete",
                "-inet6",
                "8000::/1",
                "fe80::2%en1",
                "-ifscope",
                "en1"
            ]
        );
    }
}
