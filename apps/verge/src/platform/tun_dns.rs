//! Read-only Linux DNS route check. No DNS queries or network settings writes.
//! A matching route cannot prove that individual applications use system DNS.
use crate::network_test::parse_resolv_conf_nameservers;

const PEER: &str = "198.18.0.2";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DnsWarning {
    OutsideTun,
    Unverified,
}

impl DnsWarning {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::OutsideTun => "tun.dns.outside",
            Self::Unverified => "tun.dns.unverified",
        }
    }
}

pub(crate) fn check() -> Option<DnsWarning> {
    let contents = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    classify(&contents, |program, args| {
        let mut command = std::process::Command::new(program);
        command.args(args).env("LC_ALL", "C");
        let output = super::network_context::run_command_with_timeout(
            command,
            std::time::Duration::from_millis(1000),
        )?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    })
}

fn device(route: &str) -> Option<&str> {
    let mut fields = route.split_whitespace();
    fields.find(|&word| word == "dev")?;
    fields.next()
}

fn classify(
    contents: &str,
    mut query: impl FnMut(&str, &[&str]) -> Option<String>,
) -> Option<DnsWarning> {
    use DnsWarning::*;
    let servers = parse_resolv_conf_nameservers(contents);
    let peer_route = query("ip", &["route", "get", PEER]);
    let Some(tun) = peer_route
        .as_deref()
        .and_then(device)
        .filter(|name| name.starts_with("utun"))
    else {
        return Some(Unverified);
    };
    if servers.is_empty() {
        return Some(Unverified);
    }
    let mut warning = None;
    for server in servers {
        if server == PEER {
            continue;
        }
        if matches!(server.as_str(), "127.0.0.53" | "127.0.0.54") {
            // A running resolved service alone does not imply a per-link DNS route.
            let has = |s: Option<String>, value: &str| {
                s.is_some_and(|s| s.split_whitespace().any(|v| v == value))
            };
            if !has(query("resolvectl", &["dns", tun]), PEER)
                || !has(query("resolvectl", &["domain", tun]), "~.")
            {
                warning = Some(Unverified);
            }
            continue;
        }
        let route = query("ip", &["route", "get", &server]);
        match route.as_deref().and_then(device) {
            Some(dev) if dev == tun => {}
            None | Some("lo") => warning = Some(Unverified),
            Some(_) => return Some(OutsideTun),
        }
    }
    warning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_dns_routes_detect_direct_and_mixed_resolvers() {
        fn route(_: &str, args: &[&str]) -> Option<String> {
            match args.last().copied()? {
                PEER | "203.0.113.1" => Some("dev utun2 src 198.18.0.1".into()),
                "192.0.2.1" | "2001:db8::1" => Some("dev eth0".into()),
                "127.0.0.1" => Some("local dev lo".into()),
                _ => None,
            }
        }
        assert_eq!(classify("nameserver 203.0.113.1", route), None);
        for servers in [
            "nameserver 192.0.2.1",
            "nameserver 198.18.0.2\nnameserver 2001:db8::1",
        ] {
            assert_eq!(classify(servers, route), Some(DnsWarning::OutsideTun));
        }
        for servers in ["", "nameserver 127.0.0.1", "nameserver 127.0.0.53"] {
            assert_eq!(classify(servers, route), Some(DnsWarning::Unverified));
        }
        assert_eq!(
            classify("nameserver 198.18.0.2", |_, _| None),
            Some(DnsWarning::Unverified)
        );
    }

    #[test]
    fn resolved_requires_both_the_peer_and_catch_all_domain() {
        for domain in ["~.", "~example.invalid"] {
            let result = classify("nameserver 127.0.0.53", |program, args| {
                match (program, args) {
                    ("ip", ["route", "get", PEER]) => Some("dev utun1".into()),
                    ("resolvectl", ["dns", "utun1"]) => Some("Link 2 (utun1): 198.18.0.2".into()),
                    ("resolvectl", ["domain", "utun1"]) => {
                        Some(format!("Link 2 (utun1): {domain}"))
                    }
                    _ => None,
                }
            });
            assert_eq!(result, (domain != "~.").then_some(DnsWarning::Unverified));
        }
    }
}
