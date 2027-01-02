use std::{collections::HashMap, net::IpAddr};

use ipnet::IpNet;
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
pub(crate) fn probe_routes(tun_device: &str) -> Option<ProbeRoutes> {
    let mut table = std::ptr::null_mut();
    if unsafe { GetIpForwardTable2(AF_UNSPEC, &raw mut table) } != 0 || table.is_null() {
        return None;
    }
    // SAFETY: IP Helper owns the variable-length array of NumEntries rows until
    // FreeMibTable. We only retain owned names and network prefixes.
    let routes = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*table).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let snapshot = ProbeRoutes::new(routes, tun_device, interface_info);
    unsafe { FreeMibTable(table.cast()) };
    Some(snapshot)
}

fn interface_info(index: u32, family: ADDRESS_FAMILY) -> Option<(String, Option<u32>)> {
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
    {
        return None;
    }
    let end = adapter.Alias.iter().position(|&ch| ch == 0)?;
    Some((
        String::from_utf16(&adapter.Alias[..end]).ok()?,
        (!ip.DisableDefaultRoutes).then_some(ip.Metric),
    ))
}

pub(crate) struct ProbeRoutes {
    v4: FamilyRoutes,
    v6: FamilyRoutes,
}

#[derive(Default)]
struct FamilyRoutes {
    has_tun_default: bool,
    // Combined metric, interface index and adapter name.
    best: Option<(u64, u32, String)>,
    specific: Vec<(u32, IpNet)>,
}

impl ProbeRoutes {
    fn new(
        routes: &[MIB_IPFORWARD_ROW2],
        tun_device: &str,
        lookup: impl Fn(u32, ADDRESS_FAMILY) -> Option<(String, Option<u32>)>,
    ) -> Self {
        let mut snapshot = Self {
            v4: FamilyRoutes::default(),
            v6: FamilyRoutes::default(),
        };
        let mut interfaces = HashMap::new();
        for route in routes {
            if route.Loopback || (!route.Immortal && route.ValidLifetime == 0) {
                continue;
            }
            let dest = &route.DestinationPrefix;
            // SAFETY: every SOCKADDR_INET variant starts with the address family,
            // which determines the active address union member below.
            let family = unsafe { dest.Prefix.si_family };
            let (table, ip) = unsafe {
                match family {
                    AF_INET => (
                        &mut snapshot.v4,
                        IpAddr::from(dest.Prefix.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()),
                    ),
                    AF_INET6 => (
                        &mut snapshot.v6,
                        IpAddr::from(dest.Prefix.Ipv6.sin6_addr.u.Byte),
                    ),
                    _ => continue,
                }
            };
            let index = route.InterfaceIndex;
            let Some((name, metric)) = interfaces
                .entry((index, family))
                .or_insert_with(|| lookup(index, family))
                .as_ref()
            else {
                continue;
            };
            // The TUN can have connected routes in both families even if only
            // one family has a default route. Neither subnet is a competing VPN.
            if name.eq_ignore_ascii_case(tun_device) {
                if dest.PrefixLength == 0 && metric.is_some() {
                    table.has_tun_default = true;
                }
                continue;
            }
            // Even VPN adapters with DisableDefaultRoutes can own subnet and host
            // routes. Collect them before filtering eligible default gateways.
            if dest.PrefixLength != 0 {
                if !ip.is_multicast()
                    && !ip.is_loopback()
                    && !matches!(ip, IpAddr::V4(addr) if addr.is_broadcast())
                    && let Ok(net) = IpNet::new(ip, dest.PrefixLength)
                {
                    table.specific.push((index, net));
                }
                continue;
            }
            if let Some(metric) = *metric
                && !name.is_empty()
            {
                let candidate = (
                    u64::from(route.Metric) + u64::from(metric),
                    index,
                    name.clone(),
                );
                if table.best.as_ref().is_none_or(|best| candidate < *best) {
                    table.best = Some(candidate);
                }
            }
        }
        snapshot
    }

    pub(crate) fn interface_for(&self, server: &str) -> Option<String> {
        let server = server.trim();
        if let Ok(ip) = server
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
        {
            let ip = ip.to_canonical();
            if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
                return None;
            }
            let table = if ip.is_ipv4() { &self.v4 } else { &self.v6 };
            let (_, index, name) = table.best.as_ref()?;
            if !table.has_tun_default {
                return None;
            }
            return (!table.conflicts(*index, Some(ip))).then(|| name.clone());
        }

        // Do not pre-resolve names outside Mihomo's hosts and DNS policy. Even
        // without an IPv6 default, a VPN may own a subnet matching an answer.
        if server.is_empty() || server.contains(':') {
            return None;
        }
        let table = if self.v4.best.is_some() {
            &self.v4
        } else {
            &self.v6
        };
        if !table.has_tun_default {
            return None;
        }
        let (_, index, name) = table.best.as_ref()?;
        if self
            .v6
            .best
            .as_ref()
            .is_some_and(|(_, other, _)| other != index)
            || self.v4.conflicts(*index, None)
            || self.v6.conflicts(*index, None)
        {
            return None;
        }
        Some(name.clone())
    }
}

impl FamilyRoutes {
    fn conflicts(&self, index: u32, ip: Option<IpAddr>) -> bool {
        self.specific.iter().any(|(other, net)| {
            // Keep the split-default safeguard and leave more-specific routes
            // on other adapters to Windows. Link-local IPv6 routes are present
            // on every adapter and need a scope, so ignore them for DNS names.
            net.prefix_len() == 1
                || (*other != index
                    && match ip {
                        Some(ip) => net.contains(&ip),
                        None => !matches!(net, IpNet::V6(v6) if v6.addr().is_unicast_link_local()),
                    })
        })
    }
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

    fn lookup(index: u32, _: ADDRESS_FAMILY) -> Option<(String, Option<u32>)> {
        match index {
            1 => Some(("VERGE".into(), Some(1))),
            2 => Some(("Wi-Fi".into(), Some(40))),
            3 => Some(("以太网".into(), Some(10))),
            4 => Some(("VPN".into(), None)),
            _ => None,
        }
    }

    fn interface(routes: &[MIB_IPFORWARD_ROW2], server: &str) -> Option<String> {
        ProbeRoutes::new(routes, "Verge", lookup).interface_for(server)
    }

    #[test]
    fn prefers_lowest_combined_route_and_interface_metric_outside_tun() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(3, AF_INET, 20),
            route(3, AF_INET6, 0),
        ];
        assert_eq!(interface(&routes, "203.0.113.7").as_deref(), Some("以太网"));
        routes[2].Metric = 50;
        assert_eq!(interface(&routes, "203.0.113.7").as_deref(), Some("Wi-Fi"));
    }

    #[test]
    fn leaves_routing_alone_after_tun_disconnect_or_with_split_defaults() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(3, AF_INET, 2),
        ];
        assert_eq!(interface(&routes[1..], "203.0.113.7"), None);
        routes[2].DestinationPrefix.PrefixLength = 1;
        assert_eq!(interface(&routes, "203.0.113.7"), None);
    }

    #[test]
    fn preserves_split_vpn_subnets_and_host_routes_without_a_default_gateway() {
        // Interface 4 has no eligible default, but its routes must still win.
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(4, AF_INET, 0),
        ];
        for (prefix, network) in [(8, [10, 0, 0, 0]), (24, [10, 1, 2, 0]), (32, [10, 1, 2, 3])] {
            let dest = &mut routes[2].DestinationPrefix;
            dest.PrefixLength = prefix;
            dest.Prefix.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(network);
            assert_eq!(interface(&routes, "10.1.2.3"), None);
            assert_eq!(interface(&routes, "vpn.example"), None);
            assert_eq!(interface(&routes, "203.0.113.7").as_deref(), Some("Wi-Fi"));
        }
        routes[2].ValidLifetime = 0;
        assert_eq!(interface(&routes, "vpn.example").as_deref(), Some("Wi-Fi"));
    }

    #[test]
    fn own_ipv6_subnet_and_disconnected_routes_do_not_block_ipv4_hostname_probes() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(1, AF_INET6, 0),
            route(5, AF_INET, 0),
        ];
        routes[2].DestinationPrefix.PrefixLength = 126;
        routes[2].DestinationPrefix.Prefix.Ipv6.sin6_addr.u.Byte = "fdfe:dcba:9876::"
            .parse::<std::net::Ipv6Addr>()
            .unwrap()
            .octets();
        routes[3].DestinationPrefix.PrefixLength = 8;
        assert_eq!(
            interface(&routes, "public.example").as_deref(),
            Some("Wi-Fi")
        );
        routes[2].InterfaceIndex = 4;
        assert_eq!(interface(&routes, "public.example"), None);
    }

    #[test]
    fn requires_a_tun_default_in_the_same_family_and_respects_ipv6_subnets() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET6, 1),
            route(4, AF_INET6, 0),
        ];
        assert_eq!(interface(&routes, "2001:db8::1"), None);
        routes[0] = route(1, AF_INET6, 0);
        let dest = &mut routes[2].DestinationPrefix;
        dest.PrefixLength = 64;
        dest.Prefix.Ipv6.sin6_addr.u.Byte =
            "fd00::".parse::<std::net::Ipv6Addr>().unwrap().octets();
        assert_eq!(interface(&routes, "[fd00::1]"), None);
        assert_eq!(interface(&routes, "2001:db8::1").as_deref(), Some("Wi-Fi"));
        assert_eq!(interface(&routes, "203.0.113.7"), None);
    }
    #[test]
    fn checks_both_families_for_hostnames_and_unmaps_ipv4_literals() {
        let mut routes = [
            route(1, AF_INET, 0),
            route(2, AF_INET, 1),
            route(4, AF_INET6, 0),
            route(4, AF_INET, 0),
            route(1, AF_INET6, 0),
            route(2, AF_INET6, 1),
        ];
        routes[2].DestinationPrefix.PrefixLength = 64;
        routes[2].DestinationPrefix.Prefix.Ipv6.sin6_addr.u.Byte =
            "fd00::".parse::<std::net::Ipv6Addr>().unwrap().octets();
        assert_eq!(interface(&routes[..3], "vpn.example"), None);
        routes[2].DestinationPrefix.Prefix.Ipv6.sin6_addr.u.Byte =
            "fe80::".parse::<std::net::Ipv6Addr>().unwrap().octets();
        assert_eq!(
            interface(&routes[..3], "public.example").as_deref(),
            Some("Wi-Fi")
        );
        routes[3].DestinationPrefix.PrefixLength = 8;
        routes[3].DestinationPrefix.Prefix.Ipv4.sin_addr.S_un.S_addr =
            u32::from_ne_bytes([10, 0, 0, 0]);
        assert_eq!(interface(&routes, "::ffff:10.1.2.3"), None);
        assert_eq!(interface(&routes, "2001:db8::1").as_deref(), Some("Wi-Fi"));
    }
}
