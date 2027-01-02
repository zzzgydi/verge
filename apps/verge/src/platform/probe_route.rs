use windows_sys::Win32::{
    NetworkManagement::{
        IpHelper::{
            FreeMibTable, GetIfEntry2, GetIpForwardTable2, GetIpInterfaceEntry,
            IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_ROW2, MIB_IPFORWARD_ROW2, MIB_IPINTERFACE_ROW,
        },
        Ndis::IfOperStatusUp,
    },
    Networking::WinSock::{ADDRESS_FAMILY, AF_INET, AF_INET6, AF_UNSPEC},
};

/// The standalone probe core cannot use the main core's TUN interface monitor.
pub(crate) fn probe_outbound_interface(tun_device: &str) -> Option<String> {
    let mut table = std::ptr::null_mut();
    if unsafe { GetIpForwardTable2(AF_UNSPEC, &raw mut table) } != 0 || table.is_null() {
        return None;
    }
    // SAFETY: IP Helper owns the variable-length array of NumEntries rows until
    // FreeMibTable. Only the selected interface's owned name escapes this scope.
    let routes = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let name = select_interface(routes, tun_device, interface_info);
    unsafe { FreeMibTable(table.cast()) };
    name
}

fn interface_info(index: u32, family: ADDRESS_FAMILY) -> Option<(String, u32)> {
    let mut adapter = MIB_IF_ROW2 {
        InterfaceIndex: index,
        ..Default::default()
    };
    let mut ip = MIB_IPINTERFACE_ROW {
        InterfaceIndex: index,
        Family: family,
        ..Default::default()
    };
    if unsafe { GetIfEntry2(&raw mut adapter) } != 0
        || adapter.OperStatus != IfOperStatusUp
        || adapter.Type == IF_TYPE_SOFTWARE_LOOPBACK
        || unsafe { GetIpInterfaceEntry(&raw mut ip) } != 0
        || !ip.Connected
        || ip.DisableDefaultRoutes
    {
        return None;
    }
    let end = adapter.Alias.iter().position(|&ch| ch == 0)?;
    Some((String::from_utf16(&adapter.Alias[..end]).ok()?, ip.Metric))
}

fn select_interface(
    routes: &[MIB_IPFORWARD_ROW2],
    tun_device: &str,
    lookup: impl Fn(u32, ADDRESS_FAMILY) -> Option<(String, u32)>,
) -> Option<String> {
    // A probe may have waited for a slot while TUN was disconnected.
    // Don't pin a stale uplink or override a VPN's split default routes.
    let mut tun_default = false;
    let mut best = None;
    for route in routes {
        let prefix = route.DestinationPrefix.PrefixLength;
        if prefix > 1 || route.Loopback || (!route.Immortal && route.ValidLifetime == 0) {
            continue;
        }
        // SAFETY: every SOCKADDR_INET variant starts with the address family.
        let family = unsafe { route.DestinationPrefix.Prefix.si_family };
        if !matches!(family, AF_INET | AF_INET6) {
            continue;
        }
        let Some((name, metric)) = lookup(route.InterfaceIndex, family) else {
            continue;
        };
        if name.eq_ignore_ascii_case(tun_device) {
            tun_default |= prefix == 0;
            continue;
        }
        if prefix == 1 {
            return None;
        }
        let cost = u64::from(route.Metric) + u64::from(metric);
        let key = (family != AF_INET, cost, route.InterfaceIndex);
        if !name.is_empty() && best.as_ref().is_none_or(|(prev, _)| key < *prev) {
            best = Some((key, name));
        }
    }
    if !tun_default {
        return None;
    }
    best.map(|(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(index: u32, family: ADDRESS_FAMILY, metric: u32) -> MIB_IPFORWARD_ROW2 {
        let mut row = MIB_IPFORWARD_ROW2 {
            InterfaceIndex: index,
            Metric: metric,
            ValidLifetime: u32::MAX,
            ..Default::default()
        };
        row.DestinationPrefix.Prefix.si_family = family;
        row
    }

    fn lookup(index: u32, _: ADDRESS_FAMILY) -> Option<(String, u32)> {
        match index {
            1 => Some(("VERGE".into(), 1)),
            2 => Some(("Wi-Fi".into(), 40)),
            3 => Some(("以太网".into(), 10)),
            _ => None,
        }
    }

    #[test]
    fn prefers_ipv4_then_combined_route_and_interface_metric_outside_tun() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(3, AF_INET, 20),
            route(3, AF_INET6, 0),
        ];
        assert_eq!(
            select_interface(&routes, "Verge", lookup).as_deref(),
            Some("以太网")
        );
        routes[2].Metric = 50;
        assert_eq!(
            select_interface(&routes, "Verge", lookup).as_deref(),
            Some("Wi-Fi")
        );
    }

    #[test]
    fn leaves_routing_alone_after_tun_disconnect_or_with_split_defaults() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(3, AF_INET, 2),
        ];
        assert_eq!(select_interface(&routes[1..], "Verge", lookup), None);
        routes[2].DestinationPrefix.PrefixLength = 1;
        assert_eq!(select_interface(&routes, "Verge", lookup), None);
    }

    #[test]
    fn falls_back_to_ipv6_only_for_a_usable_default_route() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(3, AF_INET, 2),
            route(4, AF_INET, 0),
            route(2, AF_INET6, 1),
        ];
        routes[1].DestinationPrefix.PrefixLength = 24;
        routes[2].ValidLifetime = 0;
        assert_eq!(
            select_interface(&routes, "Verge", lookup).as_deref(),
            Some("Wi-Fi")
        );
        routes[4].Loopback = true;
        assert_eq!(select_interface(&routes, "Verge", lookup), None);
    }
}
