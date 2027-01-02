use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    config::metrics::IpFamilyObservation,
    domain::{
        AppError, Connection, CustomIpFieldMapping, CustomIpResponseFormat, ErrorCode,
        IpEndpointInfo, IpProviderKind, IpProviderSettings, MultiSourceProbe, NetworkTestSite,
        OutboundIpPair, ProxySnapshot, RouteProbeResult, RuleEntry, RunMode, RuntimeSettings,
        SiteRouteKind, classify_route, extract_json_dot_path, normalize_ip_provider_settings,
        parse_custom_ip_response, parse_plaintext_ip, validate_ip_provider_settings,
    },
};

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const IPV6_PROBE_MAX_TIMEOUT: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
pub const MAX_SITE_PROBE_CONCURRENCY: usize = 6;
pub const MAX_RESPONSE_BODY_BYTES: usize = 64 * 1024;
const PROBE_USER_AGENT: &str = "Verge-NetworkTest/1.0";

pub const ERROR_PROXY_UNAVAILABLE: &str = "proxy_unavailable";
pub const ERROR_TIMEOUT: &str = "Timeout";
pub const ERROR_CONNECT_FAILED: &str = "Connection failed";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CloudflareTrace {
    pub ip: Option<String>,
    pub loc: Option<String>,
    pub colo: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalNetworkInterface {
    pub name: String,
    pub wifi_ssid: Option<String>,
    pub lan_ipv4: Option<String>,
    pub local_ipv6: Option<String>,
    pub dns_servers: Vec<String>,
    pub is_primary: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalNetworkSnapshot {
    pub interface_name: Option<String>,
    pub wifi_ssid: Option<String>,
    pub lan_ipv4: Option<String>,
    pub local_ipv6: Option<String>,
    pub dns_servers: Vec<String>,
    pub interfaces: Vec<LocalNetworkInterface>,
}

impl LocalNetworkSnapshot {
    pub fn resolve_interface(&self, selected: Option<&str>) -> Option<LocalNetworkInterface> {
        if !self.interfaces.is_empty() {
            if let Some(name) = selected.map(str::trim).filter(|value| !value.is_empty())
                && let Some(found) = self.interfaces.iter().find(|iface| iface.name == name)
            {
                return Some(found.clone());
            }
            return self
                .interfaces
                .iter()
                .find(|iface| iface.is_primary)
                .or_else(|| self.interfaces.first())
                .cloned();
        }
        if self.interface_name.is_some()
            || self.wifi_ssid.is_some()
            || self.lan_ipv4.is_some()
            || self.local_ipv6.is_some()
            || !self.dns_servers.is_empty()
        {
            return Some(LocalNetworkInterface {
                name: self.interface_name.clone().unwrap_or_default(),
                wifi_ssid: self.wifi_ssid.clone(),
                lan_ipv4: self.lan_ipv4.clone(),
                local_ipv6: self.local_ipv6.clone(),
                dns_servers: self.dns_servers.clone(),
                is_primary: true,
            });
        }
        None
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SingleSiteProbeSample {
    pub site_id: String,
    pub latency_ms: Option<u32>,
    pub ok: bool,
    pub error: Option<String>,
    pub route_kind: SiteRouteKind,
    pub route_label: String,
}

fn format_proxy_host(raw_host: &str) -> String {
    match raw_host.trim() {
        "" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1".to_owned(),
        other if other.contains(':') && !other.starts_with('[') => format!("[{other}]"),
        other => other.to_owned(),
    }
}

pub fn resolve_local_proxy_url(runtime: Option<&RuntimeSettings>) -> Option<String> {
    let runtime = runtime?;
    if runtime.system_proxy_endpoint.port > 0 {
        let host = format_proxy_host(&runtime.system_proxy_endpoint.host);
        return Some(format!(
            "http://{host}:{}",
            runtime.system_proxy_endpoint.port
        ));
    }
    if let Some(socks) = runtime
        .system_proxy_socks_endpoint
        .as_ref()
        .filter(|endpoint| endpoint.port > 0)
    {
        let host = format_proxy_host(&socks.host);
        return Some(format!("socks5h://{host}:{}", socks.port));
    }
    None
}

pub fn build_direct_client(timeout: Duration) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .connect_timeout(timeout.min(CONNECT_TIMEOUT))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(4))
        .user_agent(PROBE_USER_AGENT)
        .build()
        .map_err(sanitize_reqwest_error)
}

pub fn build_proxy_client(
    proxy_url: &str,
    timeout: Duration,
) -> Result<reqwest::blocking::Client, String> {
    let proxy = reqwest::Proxy::all(proxy_url).map_err(sanitize_reqwest_error)?;
    reqwest::blocking::Client::builder()
        .proxy(proxy)
        .connect_timeout(timeout.min(CONNECT_TIMEOUT))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(4))
        .user_agent(PROBE_USER_AGENT)
        .build()
        .map_err(sanitize_reqwest_error)
}

fn sanitize_reqwest_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        return ERROR_TIMEOUT.into();
    }
    if error.is_connect() {
        return ERROR_CONNECT_FAILED.into();
    }
    error.without_url().to_string()
}

fn elapsed_ms(started: Instant) -> u32 {
    let millis = started.elapsed().as_millis();
    millis.clamp(1, u128::from(u32::MAX)) as u32
}

pub(crate) fn read_bounded_text_from_reader<R: Read>(
    reader: R,
    max_bytes: usize,
    deadline: Instant,
) -> Result<String, String> {
    let mut limited = reader.take(max_bytes as u64);
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if Instant::now() >= deadline {
            return Err(ERROR_TIMEOUT.into());
        }
        match limited.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.len() >= max_bytes {
                    break;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                return Err(ERROR_TIMEOUT.into());
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    String::from_utf8(buffer).map_err(|error| error.to_string())
}

pub fn parse_cloudflare_trace(body: &str) -> CloudflareTrace {
    let mut trace = CloudflareTrace::default();
    for line in body.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "ip" => trace.ip = Some(value.to_owned()),
            "loc" => trace.loc = Some(value.to_ascii_uppercase()),
            "colo" => trace.colo = Some(value.to_ascii_uppercase()),
            _ => {}
        }
    }
    trace
}

fn parse_provider_json<T: serde::de::DeserializeOwned>(
    body: &str,
    provider: &str,
) -> Result<T, String> {
    serde_json::from_str(body).map_err(|error| format!("invalid {provider} response: {error}"))
}

fn valid_provider_ip(ip: Option<String>, provider: &str) -> Result<String, String> {
    ip.filter(|value| value.parse::<IpAddr>().is_ok())
        .ok_or_else(|| format!("{provider} response missing valid ip"))
}

fn provider_country_code(code: Option<String>, fallback: Option<String>) -> Option<String> {
    code.or_else(|| {
        fallback.filter(|code| code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
    })
    .map(|code| code.to_ascii_uppercase())
}

fn provider_asn_org(asn: Option<String>, org: Option<String>) -> (Option<String>, Option<String>) {
    if asn.is_some() {
        (asn, org)
    } else {
        split_asn_org(org.as_deref())
    }
}

#[derive(Deserialize)]
struct IpinfoPayload {
    ip: Option<String>,
    city: Option<String>,
    country: Option<String>,
    org: Option<String>,
}

pub fn parse_ipinfo_json(body: &str) -> Result<IpEndpointInfo, String> {
    let payload: IpinfoPayload = parse_provider_json(body, "ipinfo")?;
    let ip = clean_opt_text(payload.ip).ok_or_else(|| "ipinfo response missing ip".to_owned())?;
    let (asn, isp) = split_asn_org(payload.org.as_deref());
    let country_code = provider_country_code(clean_opt_text(payload.country), None);
    Ok(IpEndpointInfo {
        ip,
        country: None,
        country_code,
        city: clean_opt_text(payload.city),
        asn,
        isp,
        latency_ms: None,
        error: None,
    })
}

fn parse_asn_json_value(value: serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Number(num) => Some(format!("AS{num}")),
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.starts_with("AS") || trimmed.starts_with("as") {
                Some(trimmed.to_ascii_uppercase())
            } else {
                Some(format!("AS{trimmed}"))
            }
        }
        _ => None,
    }
}

fn clean_opt_text(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

#[derive(Deserialize)]
struct IpwhoConnection {
    asn: Option<serde_json::Value>,
    isp: Option<String>,
    org: Option<String>,
}

#[derive(Deserialize)]
struct IpwhoPayload {
    #[serde(default)]
    success: bool,
    ip: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
    city: Option<String>,
    connection: Option<IpwhoConnection>,
    message: Option<String>,
}

pub fn parse_ipwho_json(body: &str) -> Result<IpEndpointInfo, String> {
    let payload: IpwhoPayload = parse_provider_json(body, "ipwho")?;
    if !payload.success {
        return Err(payload
            .message
            .unwrap_or_else(|| "ipwho probe returned failure".into()));
    }
    let ip = clean_opt_text(payload.ip).ok_or_else(|| "ipwho response missing ip".to_owned())?;
    let (asn, isp) = match payload.connection {
        Some(conn) => {
            let asn = conn.asn.and_then(parse_asn_json_value);
            let isp = clean_opt_text(conn.isp.or(conn.org));
            (asn, isp)
        }
        None => (None, None),
    };
    Ok(IpEndpointInfo {
        ip,
        country: clean_opt_text(payload.country),
        country_code: provider_country_code(clean_opt_text(payload.country_code), None),
        city: clean_opt_text(payload.city),
        asn,
        isp,
        latency_ms: None,
        error: None,
    })
}

#[derive(Deserialize)]
struct IpSbPayload {
    ip: Option<String>,
    country: Option<String>,
    country_code: Option<String>,
    region: Option<String>,
    city: Option<String>,
    asn: Option<serde_json::Value>,
    isp: Option<String>,
    organization: Option<String>,
    asn_organization: Option<String>,
}

pub fn parse_ipsb_json(body: &str) -> Result<IpEndpointInfo, String> {
    let payload: IpSbPayload = parse_provider_json(body, "ip.sb")?;
    let ip = valid_provider_ip(clean_opt_text(payload.ip), "ip.sb")?;
    let country_code = provider_country_code(clean_opt_text(payload.country_code), None);
    let city = clean_opt_text(payload.city).or_else(|| clean_opt_text(payload.region));
    let asn = payload.asn.and_then(parse_asn_json_value);
    let isp = clean_opt_text(payload.isp)
        .or_else(|| clean_opt_text(payload.organization))
        .or_else(|| clean_opt_text(payload.asn_organization));
    Ok(IpEndpointInfo {
        ip,
        country: clean_opt_text(payload.country),
        country_code,
        city,
        asn,
        isp,
        latency_ms: None,
        error: None,
    })
}

#[derive(Deserialize)]
struct IpApiCoPayload {
    #[serde(default)]
    error: bool,
    reason: Option<String>,
    message: Option<String>,
    ip: Option<String>,
    country_name: Option<String>,
    country_code: Option<String>,
    country: Option<String>,
    region: Option<String>,
    city: Option<String>,
    asn: Option<serde_json::Value>,
    org: Option<String>,
}

pub fn parse_ipapico_json(body: &str) -> Result<IpEndpointInfo, String> {
    let payload: IpApiCoPayload = parse_provider_json(body, "ipapi.co")?;
    if payload.error {
        return Err(clean_opt_text(payload.message)
            .or_else(|| clean_opt_text(payload.reason))
            .unwrap_or_else(|| "ipapi.co probe returned failure".into()));
    }
    let ip = valid_provider_ip(clean_opt_text(payload.ip), "ipapi.co")?;
    let country_code = provider_country_code(
        clean_opt_text(payload.country_code),
        clean_opt_text(payload.country),
    );
    let city = clean_opt_text(payload.city).or_else(|| clean_opt_text(payload.region));
    let (asn, isp) = provider_asn_org(
        payload.asn.and_then(parse_asn_json_value),
        clean_opt_text(payload.org),
    );
    Ok(IpEndpointInfo {
        ip,
        country: clean_opt_text(payload.country_name),
        country_code,
        city,
        asn,
        isp,
        latency_ms: None,
        error: None,
    })
}

#[derive(Deserialize)]
struct IpifyPayload {
    ip: String,
}

pub fn parse_ipify_body(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(payload) = serde_json::from_str::<IpifyPayload>(trimmed) {
        let ip = payload.ip.trim();
        if !ip.is_empty() {
            return Some(ip.to_owned());
        }
    }
    if trimmed.parse::<Ipv4Addr>().is_ok() || trimmed.parse::<Ipv6Addr>().is_ok() {
        return Some(trimmed.to_owned());
    }
    None
}

pub fn split_asn_org(org: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(trimmed) = org.map(str::trim).filter(|value| !value.is_empty()) else {
        return (None, None);
    };
    let (first, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
    if let Some(prefix) = first.get(..2)
        && prefix.eq_ignore_ascii_case("AS")
        && first.len() > 2
        && first[2..].bytes().all(|byte| byte.is_ascii_digit())
    {
        let isp = rest.trim();
        return (
            Some(first.to_ascii_uppercase()),
            (!isp.is_empty()).then(|| isp.to_owned()),
        );
    }
    (None, Some(trimmed.to_owned()))
}

fn fetch_text(client: &reqwest::blocking::Client, url: &str) -> Result<(String, u32), String> {
    fetch_text_with_timeout(client, url, PROBE_TIMEOUT)
}

fn fetch_text_with_timeout(
    client: &reqwest::blocking::Client,
    url: &str,
    timeout: Duration,
) -> Result<(String, u32), String> {
    let started = Instant::now();
    let deadline = started + timeout;
    let response = client
        .get(url)
        .timeout(timeout)
        .send()
        .map_err(sanitize_reqwest_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let body = read_bounded_text_from_reader(response, MAX_RESPONSE_BODY_BYTES, deadline)?;
    Ok((body, elapsed_ms(started)))
}

fn probe_ipv4_with_client(client: &reqwest::blocking::Client) -> Result<IpEndpointInfo, String> {
    let mut last_error = String::new();

    match fetch_text(client, "https://ipinfo.io/json") {
        Ok((body, rtt)) => match parse_ipinfo_json(&body) {
            Ok(mut info) if info.ip.parse::<Ipv4Addr>().is_ok() => {
                info.latency_ms = Some(rtt);
                return Ok(info);
            }
            Ok(_) => {}
            Err(error) => last_error = error,
        },
        Err(error) => last_error = error,
    }

    match fetch_text(client, "https://ipwho.is/") {
        Ok((body, rtt)) => match parse_ipwho_json(&body) {
            Ok(mut info) if info.ip.parse::<Ipv4Addr>().is_ok() => {
                info.latency_ms = Some(rtt);
                return Ok(info);
            }
            Ok(_) => {}
            Err(error) => last_error = error,
        },
        Err(error) => last_error = error,
    }

    match fetch_text(client, "https://1.1.1.1/cdn-cgi/trace") {
        Ok((body, rtt)) => {
            let trace = parse_cloudflare_trace(&body);
            if let Some(ip) = trace.ip.filter(|value| value.parse::<Ipv4Addr>().is_ok()) {
                return Ok(IpEndpointInfo {
                    ip,
                    country: None,
                    country_code: trace.loc,
                    city: None,
                    asn: None,
                    isp: None,
                    latency_ms: Some(rtt),
                    error: None,
                });
            }
        }
        Err(error) => last_error = error,
    }

    match fetch_text(client, "https://api4.ipify.org?format=json")
        .or_else(|_| fetch_text(client, "https://api.ipify.org?format=json"))
    {
        Ok((body, rtt)) => {
            if let Some(ip) = parse_ipify_body(&body).filter(|v| v.parse::<Ipv4Addr>().is_ok()) {
                return Ok(IpEndpointInfo {
                    ip,
                    latency_ms: Some(rtt),
                    ..IpEndpointInfo::default()
                });
            }
            Err("no IPv4 address returned".into())
        }
        Err(error) => Err(if last_error.is_empty() {
            error
        } else {
            last_error
        }),
    }
}

fn probe_ipv6_with_client(client: &reqwest::blocking::Client) -> Option<IpEndpointInfo> {
    if let Ok((body, rtt)) = fetch_text(client, "https://api6.ipify.org?format=json")
        && let Some(ip) = parse_ipify_body(&body).filter(|v| v.parse::<Ipv6Addr>().is_ok())
    {
        return Some(IpEndpointInfo {
            ip,
            latency_ms: Some(rtt),
            ..IpEndpointInfo::default()
        });
    }
    if let Ok((body, rtt)) = fetch_text(client, "https://[2606:4700:4700::1111]/cdn-cgi/trace") {
        let trace = parse_cloudflare_trace(&body);
        if let Some(ip) = trace.ip.filter(|v| v.parse::<Ipv6Addr>().is_ok()) {
            return Some(IpEndpointInfo {
                ip,
                country_code: trace.loc,
                latency_ms: Some(rtt),
                ..IpEndpointInfo::default()
            });
        }
    }
    None
}

fn probe_outbound_pair_with_client(client: &reqwest::blocking::Client) -> OutboundIpPair {
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| probe_ipv4_with_client(client));
        let v6_handle = scope.spawn(|| probe_ipv6_with_client(client));
        let v4_result = v4_handle
            .join()
            .unwrap_or_else(|_| Err("IPv4 probe panicked".into()));
        let v6_info = v6_handle.join().unwrap_or(None);
        match v4_result {
            Ok(v4_info) => OutboundIpPair {
                ipv4: Some(v4_info),
                ipv6: v6_info,
                error: None,
            },
            Err(error) => OutboundIpPair {
                ipv4: None,
                ipv6: v6_info,
                error: Some(error),
            },
        }
    })
}

pub fn probe_direct_outbound() -> OutboundIpPair {
    probe_direct_outbound_with_provider(&IpProviderSettings::default())
}

pub fn probe_direct_outbound_with_provider(provider: &IpProviderSettings) -> OutboundIpPair {
    match build_direct_client(PROBE_TIMEOUT) {
        Ok(client) => probe_outbound_pair_with_provider(&client, provider),
        Err(error) => OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error),
        },
    }
}

pub fn probe_proxy_outbound(proxy_url: Option<&str>, core_running: bool) -> OutboundIpPair {
    probe_proxy_outbound_with_provider(proxy_url, core_running, &IpProviderSettings::default())
}

pub fn probe_proxy_outbound_with_provider(
    proxy_url: Option<&str>,
    core_running: bool,
    provider: &IpProviderSettings,
) -> OutboundIpPair {
    if !core_running {
        return OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(ERROR_PROXY_UNAVAILABLE.into()),
        };
    }
    let Some(proxy_url) = proxy_url else {
        return OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(ERROR_PROXY_UNAVAILABLE.into()),
        };
    };
    match build_proxy_client(proxy_url, PROBE_TIMEOUT) {
        Ok(client) => probe_outbound_pair_with_provider(&client, provider),
        Err(error) => OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error),
        },
    }
}

fn probe_cloudflare_pair(client: &reqwest::blocking::Client) -> OutboundIpPair {
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| -> Result<IpEndpointInfo, String> {
            let (body, rtt) = fetch_text(client, "https://1.1.1.1/cdn-cgi/trace")?;
            let trace = parse_cloudflare_trace(&body);
            let ip = trace
                .ip
                .filter(|value| value.parse::<Ipv4Addr>().is_ok())
                .ok_or_else(|| "no IPv4 address returned".to_owned())?;
            Ok(IpEndpointInfo {
                ip,
                country_code: trace.loc,
                latency_ms: Some(rtt),
                ..IpEndpointInfo::default()
            })
        });
        let v6_handle = scope.spawn(|| -> Option<IpEndpointInfo> {
            let (body, rtt) =
                fetch_text(client, "https://[2606:4700:4700::1111]/cdn-cgi/trace").ok()?;
            let trace = parse_cloudflare_trace(&body);
            let ip = trace.ip.filter(|value| value.parse::<Ipv6Addr>().is_ok())?;
            Some(IpEndpointInfo {
                ip,
                country_code: trace.loc,
                latency_ms: Some(rtt),
                ..IpEndpointInfo::default()
            })
        });
        let v4_result = v4_handle
            .join()
            .unwrap_or_else(|_| Err("IPv4 probe panicked".into()));
        let v6_info = v6_handle.join().unwrap_or(None);
        match v4_result {
            Ok(v4_info) => OutboundIpPair {
                ipv4: Some(v4_info),
                ipv6: v6_info,
                error: None,
            },
            Err(error) => OutboundIpPair {
                ipv4: None,
                ipv6: v6_info,
                error: Some(error),
            },
        }
    })
}

fn probe_ipsb_pair(client: &reqwest::blocking::Client) -> OutboundIpPair {
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(
            || -> (Result<IpEndpointInfo, String>, Option<IpEndpointInfo>) {
                match fetch_text(client, "https://api.ip.sb/geoip") {
                    Ok((body, rtt)) => match parse_ipsb_json(&body) {
                        Ok(mut info) => {
                            info.latency_ms = Some(rtt);
                            if info.ip.parse::<Ipv4Addr>().is_ok() {
                                return (Ok(info), None);
                            }
                            let fallback_v6 = info.ip.parse::<Ipv6Addr>().is_ok().then_some(info);
                            let v4 = fetch_text(client, "https://api-ipv4.ip.sb/geoip").and_then(
                                |(v4_body, v4_rtt)| {
                                    let mut v4_info = parse_ipsb_json(&v4_body)?;
                                    if v4_info.ip.parse::<Ipv4Addr>().is_err() {
                                        return Err("no IPv4 address returned".into());
                                    }
                                    v4_info.latency_ms = Some(v4_rtt);
                                    Ok(v4_info)
                                },
                            );
                            (v4, fallback_v6)
                        }
                        Err(error) => (Err(error), None),
                    },
                    Err(error) => (Err(error), None),
                }
            },
        );
        let v6_handle = scope.spawn(|| -> Option<IpEndpointInfo> {
            let (body, rtt) = fetch_text(client, "https://api-ipv6.ip.sb/geoip").ok()?;
            let mut info = parse_ipsb_json(&body).ok()?;
            if info.ip.parse::<Ipv6Addr>().is_err() {
                return None;
            }
            info.latency_ms = Some(rtt);
            Some(info)
        });
        let (v4_result, fallback_v6) = v4_handle
            .join()
            .unwrap_or_else(|_| (Err("IPv4 probe panicked".into()), None));
        let v6_info = v6_handle.join().unwrap_or(None).or(fallback_v6);
        match v4_result {
            Ok(v4_info) => OutboundIpPair {
                ipv4: Some(v4_info),
                ipv6: v6_info,
                error: None,
            },
            Err(error) => OutboundIpPair {
                ipv4: None,
                ipv6: v6_info,
                error: Some(error),
            },
        }
    })
}

fn probe_single_json_endpoint<F>(
    client: &reqwest::blocking::Client,
    url: &str,
    parse: F,
) -> OutboundIpPair
where
    F: Fn(&str) -> Result<IpEndpointInfo, String>,
{
    match fetch_text(client, url).and_then(|(body, rtt)| {
        let mut info = parse(&body)?;
        info.latency_ms = Some(rtt);
        Ok(info)
    }) {
        Ok(info) if info.ip.parse::<Ipv6Addr>().is_ok() => OutboundIpPair {
            ipv4: None,
            ipv6: Some(info),
            error: None,
        },
        Ok(info) => OutboundIpPair {
            ipv4: Some(info),
            ipv6: None,
            error: None,
        },
        Err(error) => OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error),
        },
    }
}

fn probe_ipify_pair(client: &reqwest::blocking::Client) -> OutboundIpPair {
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| -> Result<IpEndpointInfo, String> {
            let (body, rtt) = fetch_text(client, "https://api4.ipify.org")?;
            let ip = parse_plaintext_ip(&body)
                .filter(|value| value.parse::<Ipv4Addr>().is_ok())
                .ok_or_else(|| "no IPv4 address returned".to_owned())?;
            Ok(IpEndpointInfo {
                ip,
                latency_ms: Some(rtt),
                ..IpEndpointInfo::default()
            })
        });
        let v6_handle = scope.spawn(|| -> Option<IpEndpointInfo> {
            let (body, rtt) = fetch_text(client, "https://api6.ipify.org").ok()?;
            let ip = parse_plaintext_ip(&body).filter(|value| value.parse::<Ipv6Addr>().is_ok())?;
            Some(IpEndpointInfo {
                ip,
                latency_ms: Some(rtt),
                ..IpEndpointInfo::default()
            })
        });
        let v4_result = v4_handle
            .join()
            .unwrap_or_else(|_| Err("IPv4 probe panicked".into()));
        let v6_info = v6_handle.join().unwrap_or(None);
        match v4_result {
            Ok(v4_info) => OutboundIpPair {
                ipv4: Some(v4_info),
                ipv6: v6_info,
                error: None,
            },
            Err(error) => OutboundIpPair {
                ipv4: None,
                ipv6: v6_info,
                error: Some(error),
            },
        }
    })
}

fn probe_custom_pair(
    client: &reqwest::blocking::Client,
    provider: &IpProviderSettings,
) -> OutboundIpPair {
    if let Err(error) = validate_ip_provider_settings(provider) {
        return OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error.message),
        };
    }
    let custom = &provider.custom;
    let v4_url = custom.ipv4_url.trim();
    let v6_url = custom.ipv6_url.trim();
    let format = custom.format;
    let mapping = &custom.mapping;

    if v6_url.is_empty() {
        return probe_single_json_endpoint(client, v4_url, |body| {
            parse_custom_ip_response(body, format, mapping).map_err(|err| err.message)
        });
    }

    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| -> Result<IpEndpointInfo, String> {
            let (body, rtt) = fetch_text(client, v4_url)?;
            let mut info =
                parse_custom_ip_response(&body, format, mapping).map_err(|err| err.message)?;
            info.latency_ms = Some(rtt);
            Ok(info)
        });
        let v6_handle = scope.spawn(|| -> Option<IpEndpointInfo> {
            let (body, rtt) = fetch_text(client, v6_url).ok()?;
            let mut info = parse_custom_ip_response(&body, format, mapping).ok()?;
            if info.ip.parse::<Ipv6Addr>().is_err() {
                return None;
            }
            info.latency_ms = Some(rtt);
            Some(info)
        });
        let v4_result = v4_handle
            .join()
            .unwrap_or_else(|_| Err("IPv4 probe panicked".into()));
        let v6_info = v6_handle.join().unwrap_or(None);
        match v4_result {
            Ok(v4_info) => OutboundIpPair {
                ipv4: Some(v4_info),
                ipv6: v6_info,
                error: None,
            },
            Err(error) => OutboundIpPair {
                ipv4: None,
                ipv6: v6_info,
                error: Some(error),
            },
        }
    })
}

fn probe_outbound_pair_with_provider(
    client: &reqwest::blocking::Client,
    provider: &IpProviderSettings,
) -> OutboundIpPair {
    match provider.active {
        IpProviderKind::Auto => probe_outbound_pair_with_client(client),
        IpProviderKind::Cloudflare => probe_cloudflare_pair(client),
        IpProviderKind::IpSb => probe_ipsb_pair(client),
        IpProviderKind::IpInfo => {
            probe_single_json_endpoint(client, "https://ipinfo.io/json", parse_ipinfo_json)
        }
        IpProviderKind::IpApiCo => {
            probe_single_json_endpoint(client, "https://ipapi.co/json/", parse_ipapico_json)
        }
        IpProviderKind::Ipify => probe_ipify_pair(client),
        IpProviderKind::Custom => probe_custom_pair(client, provider),
    }
}

/// Result of probing a single node's IPv4 / IPv6 exit address and ASN/IP-type
/// metadata through an explicit proxy URL (for example an isolated ephemeral
/// `verge-mihomo` listener).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeIpProbeResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<IpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<IpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6_error: Option<String>,
    pub provider_id: String,
}

/// Probe IPv4 and IPv6 exit IP/ASN/IP-type metadata strictly through `proxy_url`.
///
/// Safety invariants:
/// - Builds a dedicated `reqwest::blocking::Client` with `.no_proxy()` and an
///   explicit `reqwest::Proxy::all(proxy_url)?.no_proxy(None)` — never inherits
///   OS/env proxy settings, PAC, or `NO_PROXY`, and never falls back to direct.
/// - At most four requests (three Auto IPv4 attempts plus one IPv6 request),
///   no redirects or retries, a shared deadline and bounded reads (`<= 64 KiB`).
/// - Redacts any credentials from `proxy_url` out of all returned errors.
pub fn probe_exit_ip_via_proxy(
    proxy_url: &str,
    provider_settings: &IpProviderSettings,
    timeout: Duration,
) -> Result<NodeIpProbeResult, AppError> {
    if timeout.is_zero() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "probe timeout must be greater than zero",
        ));
    }

    let provider = normalize_ip_provider_settings(provider_settings)?;
    let (client, redactor) = explicit_proxy_session(proxy_url, timeout)?;
    Ok(probe_exit_ip_with_client(
        &client, &redactor, &provider, timeout,
    ))
}

fn probe_exit_ip_with_client(
    client: &reqwest::blocking::Client,
    redactor: &ProxyCredentialRedactor,
    normalized_provider: &IpProviderSettings,
    timeout: Duration,
) -> NodeIpProbeResult {
    let deadline = Instant::now() + timeout;
    let probed_at = current_unix_timestamp();

    match normalized_provider.active {
        IpProviderKind::Auto => probe_auto_observations(client, deadline, probed_at, redactor),
        IpProviderKind::Cloudflare => {
            probe_cloudflare_observations(client, deadline, probed_at, redactor)
        }
        IpProviderKind::IpSb => probe_ipsb_observations(client, deadline, probed_at, redactor),
        IpProviderKind::IpInfo => probe_single_observation_endpoint(
            client,
            "https://ipinfo.io/json",
            "ipinfo",
            deadline,
            redactor,
            |body| parse_ipinfo_observation(body, probed_at),
        ),
        IpProviderKind::IpApiCo => probe_single_observation_endpoint(
            client,
            "https://ipapi.co/json/",
            "ipapi_co",
            deadline,
            redactor,
            |body| parse_ipapico_observation(body, probed_at),
        ),
        IpProviderKind::Ipify => probe_ipify_observations(client, deadline, probed_at, redactor),
        IpProviderKind::Custom => {
            probe_custom_observations(client, normalized_provider, deadline, probed_at, redactor)
        }
    }
}

/// Measure HTTP round-trip delay in milliseconds strictly through `proxy_url`.
///
/// Safety invariants:
/// - Builds a strict explicit-proxy `reqwest::blocking::Client` (`.no_proxy()`
///   plus `reqwest::Proxy::all(proxy_url)?.no_proxy(None)`) with no redirects
///   and no retries — never inherits OS/env proxy settings or falls back to direct.
/// - Validates HTTP/HTTPS `test_url` and `timeout_ms` in `1..=60_000`.
/// - Redacts any credentials from `proxy_url` out of returned error messages.
pub fn probe_delay_via_proxy(
    proxy_url: &str,
    test_url: &str,
    timeout_ms: u32,
) -> Result<u32, AppError> {
    probe_node_delay_via_proxy(proxy_url, test_url, timeout_ms, false)
}

pub(crate) fn probe_node_delay_via_proxy(
    proxy_url: &str,
    test_url: &str,
    timeout_ms: u32,
    unified_delay: bool,
) -> Result<u32, AppError> {
    let trimmed_url = test_url.trim();
    if !(trimmed_url.starts_with("http://") || trimmed_url.starts_with("https://"))
        || trimmed_url.chars().any(char::is_control)
        || url::Url::parse(trimmed_url).is_err()
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "delay test URL must be a valid HTTP or HTTPS URL",
        ));
    }
    if !(1..=60_000).contains(&timeout_ms) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "delay test timeout must be between 1 and 60000 ms",
        ));
    }

    let timeout = Duration::from_millis(u64::from(timeout_ms));
    let (client, redactor) = explicit_proxy_session(proxy_url, timeout)?;
    probe_delay_with_client(&client, &redactor, trimmed_url, timeout, unified_delay)
}

/// A single route owns a single authenticated listener. Keep the client local
/// to that route, with independent time budgets for delay and IP metadata.
pub(crate) fn probe_route_delay_and_ip_via_proxy(
    proxy_url: &str,
    provider_settings: &IpProviderSettings,
    unified_delay: bool,
) -> (Result<u32, AppError>, Result<NodeIpProbeResult, AppError>) {
    let timeout = crate::mihomo::probe::DEFAULT_PROBE_TIMEOUT;
    let (client, redactor) = match explicit_proxy_session(proxy_url, timeout) {
        Ok(session) => session,
        Err(error) => return (Err(error.clone()), Err(error)),
    };
    let delay = probe_delay_with_client(
        &client,
        &redactor,
        "https://www.gstatic.com/generate_204",
        PROBE_TIMEOUT,
        unified_delay,
    );
    let ip = normalize_ip_provider_settings(provider_settings)
        .map(|provider| probe_exit_ip_with_client(&client, &redactor, &provider, timeout));
    (delay, ip)
}

fn probe_delay_with_client(
    client: &reqwest::blocking::Client,
    redactor: &ProxyCredentialRedactor,
    trimmed_url: &str,
    timeout: Duration,
    unified_delay: bool,
) -> Result<u32, AppError> {
    let started = Instant::now();
    let deadline = started + timeout;
    let send = |request: reqwest::blocking::RequestBuilder| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(AppError::new(ErrorCode::RequestTimeout, ERROR_TIMEOUT));
        }
        request
            .timeout(remaining)
            .send()
            .map(|response| response.status().as_u16())
            .map_err(|error| {
                let code = if error.is_timeout() {
                    ErrorCode::RequestTimeout
                } else {
                    ErrorCode::ProxyDelayFailed
                };
                AppError::new(code, redactor.redact(&sanitize_reqwest_error(error)))
            })
    };

    let mut measured_from = started;
    let status = if unified_delay {
        // Mirror Mihomo URLTest without exposing a controller on the probe core.
        // Both HEADs use the same per-node client, proxy and timeout budget.
        match send(client.head(trimmed_url))? {
            200..=399 => {
                let first_delay = elapsed_ms(started);
                measured_from = Instant::now();
                match send(client.head(trimmed_url)) {
                    Ok(status) => status,
                    Err(error) if error.code == ErrorCode::RequestTimeout => return Err(error),
                    // If the connection cannot be reused, report the successful
                    // first exchange without the time spent on the failed retry.
                    Err(_) => return Ok(first_delay),
                }
            }
            // Some custom test URLs only support the original GET probe.
            405 | 501 => {
                measured_from = Instant::now();
                send(client.get(trimmed_url))?
            }
            status => status,
        }
    } else {
        send(client.get(trimmed_url))?
    };
    if !(200..400).contains(&status) {
        let code = if status == 504 {
            ErrorCode::RequestTimeout
        } else {
            ErrorCode::ProxyDelayFailed
        };
        return Err(AppError::new(
            code,
            format!("Proxy delay test returned HTTP {status}"),
        ));
    }
    Ok(elapsed_ms(measured_from))
}

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn validate_explicit_proxy_url(proxy_url: &str) -> Result<url::Url, AppError> {
    if proxy_url.is_empty() || proxy_url.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "invalid explicit proxy URL",
        ));
    }
    let parsed = url::Url::parse(proxy_url)
        .map_err(|_| AppError::new(ErrorCode::InvalidInput, "invalid explicit proxy URL"))?;
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "explicit proxy URL must use http, https, socks5, or socks5h",
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "explicit proxy URL must include a host",
        ));
    }
    Ok(parsed)
}

fn explicit_proxy_session(
    proxy_url: &str,
    timeout: Duration,
) -> Result<(reqwest::blocking::Client, ProxyCredentialRedactor), AppError> {
    let proxy_url = proxy_url.trim();
    let parsed = validate_explicit_proxy_url(proxy_url)?;
    let redactor = ProxyCredentialRedactor::from_proxy_url(proxy_url, Some(&parsed));
    let proxy = reqwest::Proxy::all(proxy_url)
        .map_err(|error| {
            AppError::new(
                ErrorCode::InvalidInput,
                redactor.redact(&sanitize_reqwest_error(error)),
            )
        })?
        .no_proxy(None);
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .proxy(proxy)
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .user_agent(PROBE_USER_AGENT)
        .build()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                redactor.redact(&sanitize_reqwest_error(error)),
            )
        })?;
    Ok((client, redactor))
}

/// Scrubs credentials associated with `proxy_url` (and any `scheme://userinfo@`
/// embedded in `message`) from an error string before returning it to callers.
pub fn redact_proxy_error_message(message: &str, proxy_url: &str) -> String {
    let trimmed = proxy_url.trim();
    let parsed = url::Url::parse(trimmed).ok();
    let redactor = ProxyCredentialRedactor::from_proxy_url(trimmed, parsed.as_ref());
    redactor.redact(message)
}

struct ProxyCredentialRedactor {
    secret_tokens: Vec<String>,
}

impl ProxyCredentialRedactor {
    fn from_proxy_url(proxy_url: &str, parsed: Option<&url::Url>) -> Self {
        let mut tokens: Vec<String> = Vec::new();
        let trimmed = proxy_url.trim();
        if trimmed.contains('@') && !trimmed.is_empty() {
            tokens.push(trimmed.to_owned());
        }

        if let Some(url) = parsed {
            let raw_user = url.username();
            let raw_pass = url.password().unwrap_or("");
            Self::push_credential_pair(&mut tokens, raw_user, raw_pass);
        } else if let Some((_, after_scheme)) = trimmed.split_once("://") {
            let authority_end = after_scheme
                .find(['/', '?', '#'])
                .unwrap_or(after_scheme.len());
            let authority = &after_scheme[..authority_end];
            if let Some((userinfo, _)) = authority.rsplit_once('@') {
                if !userinfo.is_empty() {
                    tokens.push(userinfo.to_owned());
                }
                if let Some((raw_user, raw_pass)) = userinfo.split_once(':') {
                    Self::push_credential_pair(&mut tokens, raw_user, raw_pass);
                } else {
                    Self::push_credential_pair(&mut tokens, userinfo, "");
                }
            }
        }

        tokens.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
        tokens.dedup();
        Self {
            secret_tokens: tokens,
        }
    }

    fn push_credential_pair(tokens: &mut Vec<String>, raw_user: &str, raw_pass: &str) {
        let decoded_user = percent_encoding::percent_decode_str(raw_user)
            .decode_utf8_lossy()
            .into_owned();
        let decoded_pass = percent_encoding::percent_decode_str(raw_pass)
            .decode_utf8_lossy()
            .into_owned();

        if !raw_user.is_empty() && !raw_pass.is_empty() {
            tokens.push(format!("{raw_user}:{raw_pass}"));
        }
        if !decoded_user.is_empty() && !decoded_pass.is_empty() {
            tokens.push(format!("{decoded_user}:{decoded_pass}"));
        }
        for pass in [raw_pass, decoded_pass.as_str()] {
            if pass.len() >= 3 {
                tokens.push(pass.to_owned());
            }
        }
        for user in [raw_user, decoded_user.as_str()] {
            if user.len() >= 3 && !is_generic_network_error_word(user) {
                tokens.push(user.to_owned());
            }
        }
    }

    fn redact(&self, message: &str) -> String {
        let mut sanitized = strip_url_userinfo_in_text(message);
        for token in &self.secret_tokens {
            if !token.is_empty() && sanitized.contains(token.as_str()) {
                sanitized = sanitized.replace(token.as_str(), "[REDACTED]");
            }
        }
        sanitized
    }
}

fn is_generic_network_error_word(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "http"
            | "https"
            | "socks5"
            | "socks5h"
            | "proxy"
            | "error"
            | "timeout"
            | "failed"
            | "connection"
            | "connect"
            | "invalid"
            | "request"
            | "response"
            | "localhost"
    )
}

fn strip_url_userinfo_in_text(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;

    while let Some(rel_scheme_sep) = input[cursor..].find("://") {
        let sep_end = cursor + rel_scheme_sep + 3;
        output.push_str(&input[cursor..sep_end]);

        let rest = &input[sep_end..];
        let token_end = rest
            .find(|ch: char| {
                ch.is_whitespace() || matches!(ch, '"' | '\'' | ')' | ']' | '>' | ',' | ';')
            })
            .unwrap_or(rest.len());
        let uri_tail = &rest[..token_end];
        let authority_end = uri_tail.find(['/', '?', '#']).unwrap_or(uri_tail.len());
        let authority = &uri_tail[..authority_end];

        if let Some((_, host_part)) = authority.rsplit_once('@') {
            output.push_str("[REDACTED]@");
            output.push_str(host_part);
            output.push_str(&uri_tail[authority_end..]);
        } else {
            output.push_str(uri_tail);
        }

        cursor = sep_end + token_end;
    }

    output.push_str(&input[cursor..]);
    output
}

fn fetch_text_until_deadline(
    client: &reqwest::blocking::Client,
    url: &str,
    deadline: Instant,
    redactor: &ProxyCredentialRedactor,
) -> Result<String, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(ERROR_TIMEOUT.into());
    }
    let response = client
        .get(url)
        .timeout(remaining)
        .send()
        .map_err(|error| redactor.redact(&sanitize_reqwest_error(error)))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    read_bounded_text_from_reader(response, MAX_RESPONSE_BODY_BYTES, deadline)
        .map_err(|error| redactor.redact(&error))
}

fn normalize_ip_type_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 || trimmed.chars().any(char::is_control) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "ipv4" | "ipv6" | "true" | "false" | "null" | "unknown" | "none"
    ) {
        return None;
    }
    match lower.as_str() {
        "data center" | "data_center" | "data-center" => Some("datacenter".to_owned()),
        _ => Some(lower),
    }
}

fn extract_json_bool_dot_path(root: &serde_json::Value, path: &str) -> Option<bool> {
    let mut current = root;
    for segment in path.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    current.as_bool()
}

fn extract_known_provider_ip_type(root: &serde_json::Value) -> Option<String> {
    for path in ["company.type", "asn.type", "connection.type", "ip_type"] {
        if let Some(value) = extract_json_dot_path(root, path)
            && let Some(normalized) = normalize_ip_type_value(&value)
        {
            return Some(normalized);
        }
    }

    for (paths, label) in [
        (&["privacy.hosting", "hosting"][..], "hosting"),
        (&["privacy.mobile", "mobile"][..], "mobile"),
        (&["privacy.tor", "tor"][..], "tor"),
        (&["privacy.vpn", "vpn"][..], "vpn"),
        (&["privacy.proxy", "proxy"][..], "proxy"),
        (&["privacy.relay", "relay"][..], "relay"),
    ] {
        if paths
            .iter()
            .any(|path| extract_json_bool_dot_path(root, path) == Some(true))
        {
            return Some(label.to_owned());
        }
    }

    None
}

/// Extract an `ip_type` classification label from a provider JSON payload.
///
/// When `ip_type_path` is provided, extracts strictly from that dot-separated
/// JSON path. When `ip_type_path` is `None`, reads only explicit well-known
/// structured fields (`company.type`, `asn.type`, `connection.type`, `ip_type`,
/// or explicit boolean flags like `privacy.hosting` / `hosting` / `mobile`) and
/// returns `None` when absent without fabricating a guess.
pub(crate) fn extract_ip_type_from_json(
    root: &serde_json::Value,
    ip_type_path: Option<&str>,
) -> Option<String> {
    if let Some(path) = ip_type_path.map(str::trim).filter(|path| !path.is_empty()) {
        let raw = extract_json_dot_path(root, path)?;
        return normalize_ip_type_value(&raw);
    }
    extract_known_provider_ip_type(root)
}

fn normalize_asn_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("AS{trimmed}"));
    }
    if let Some(prefix) = trimmed.get(..2)
        && let Some(digits) = trimmed.get(2..)
        && !digits.is_empty()
        && prefix.eq_ignore_ascii_case("AS")
        && digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(trimmed.to_ascii_uppercase());
    }
    Some(trimmed.to_owned())
}

fn parse_country_pair(raw: Option<String>) -> (Option<String>, Option<String>) {
    match raw.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) {
        Some(value) if value.len() == 2 && value.bytes().all(|b| b.is_ascii_alphabetic()) => {
            (None, Some(value.to_ascii_uppercase()))
        }
        Some(value) => (Some(value), None),
        None => (None, None),
    }
}

pub(crate) fn parse_custom_observation(
    body: &str,
    format: CustomIpResponseFormat,
    mapping: &CustomIpFieldMapping,
    provider_id: &str,
    probed_at: i64,
) -> Result<IpFamilyObservation, String> {
    match format {
        CustomIpResponseFormat::PlainText => {
            let ip = parse_plaintext_ip(body).ok_or_else(|| {
                "custom plaintext response did not contain a valid IP address".to_owned()
            })?;
            Ok(IpFamilyObservation {
                ip,
                country: None,
                country_code: None,
                region: None,
                city: None,
                asn: None,
                org: None,
                ip_type: None,
                probed_at,
                provider_id: provider_id.to_owned(),
            })
        }
        CustomIpResponseFormat::Json => {
            let root: serde_json::Value = serde_json::from_str(body)
                .map_err(|error| format!("invalid custom JSON response: {error}"))?;
            let ip = extract_json_dot_path(&root, &mapping.ip_path)
                .filter(|value| value.parse::<IpAddr>().is_ok())
                .ok_or_else(|| {
                    "custom JSON response missing a valid IP at configured ip_path".to_owned()
                })?;
            let (country, country_code) =
                parse_country_pair(extract_json_dot_path(&root, &mapping.country_path));
            let region = extract_json_dot_path(&root, &mapping.region_path);
            let city = extract_json_dot_path(&root, &mapping.city_path);
            let (asn, org) = provider_asn_org(
                extract_json_dot_path(&root, &mapping.asn_path)
                    .as_deref()
                    .and_then(normalize_asn_token),
                extract_json_dot_path(&root, &mapping.org_path),
            );
            let ip_type = extract_ip_type_from_json(&root, mapping.ip_type_path.as_deref());
            Ok(IpFamilyObservation {
                ip,
                country,
                country_code,
                region,
                city,
                asn,
                org,
                ip_type,
                probed_at,
                provider_id: provider_id.to_owned(),
            })
        }
    }
}

fn parse_ipinfo_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let root: serde_json::Value = parse_provider_json(body, "ipinfo")?;
    let ip = valid_provider_ip(extract_json_dot_path(&root, "ip"), "ipinfo")?;
    let (country, country_code) = parse_country_pair(extract_json_dot_path(&root, "country"));
    let region = extract_json_dot_path(&root, "region");
    let city = extract_json_dot_path(&root, "city");
    let raw_org = extract_json_dot_path(&root, "org");
    let (mut asn, mut org) = split_asn_org(raw_org.as_deref());
    if asn.is_none() {
        asn = extract_json_dot_path(&root, "asn.asn")
            .as_deref()
            .and_then(normalize_asn_token);
    }
    if org.is_none() {
        org = extract_json_dot_path(&root, "company.name")
            .or_else(|| extract_json_dot_path(&root, "asn.name"));
    }
    let ip_type = extract_known_provider_ip_type(&root);
    Ok(IpFamilyObservation {
        ip,
        country,
        country_code,
        region,
        city,
        asn,
        org,
        ip_type,
        probed_at,
        provider_id: "ipinfo".to_owned(),
    })
}

fn parse_ipwho_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let root: serde_json::Value = parse_provider_json(body, "ipwho")?;
    if root.get("success").and_then(serde_json::Value::as_bool) != Some(true) {
        let message = extract_json_dot_path(&root, "message")
            .unwrap_or_else(|| "ipwho probe returned failure".to_owned());
        return Err(message);
    }
    let ip = valid_provider_ip(extract_json_dot_path(&root, "ip"), "ipwho")?;
    let country = extract_json_dot_path(&root, "country");
    let country_code = provider_country_code(extract_json_dot_path(&root, "country_code"), None);
    let region = extract_json_dot_path(&root, "region");
    let city = extract_json_dot_path(&root, "city");
    let asn = extract_json_dot_path(&root, "connection.asn")
        .as_deref()
        .and_then(normalize_asn_token);
    let org = extract_json_dot_path(&root, "connection.isp")
        .or_else(|| extract_json_dot_path(&root, "connection.org"));
    let ip_type = extract_known_provider_ip_type(&root);
    Ok(IpFamilyObservation {
        ip,
        country,
        country_code,
        region,
        city,
        asn,
        org,
        ip_type,
        probed_at,
        provider_id: "ipwho".to_owned(),
    })
}

fn parse_ipsb_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let root: serde_json::Value = parse_provider_json(body, "ip.sb")?;
    let ip = valid_provider_ip(extract_json_dot_path(&root, "ip"), "ip.sb")?;
    let country = extract_json_dot_path(&root, "country");
    let country_code = provider_country_code(extract_json_dot_path(&root, "country_code"), None);
    let region = extract_json_dot_path(&root, "region");
    let city = extract_json_dot_path(&root, "city");
    let asn = extract_json_dot_path(&root, "asn")
        .as_deref()
        .and_then(normalize_asn_token);
    let org = extract_json_dot_path(&root, "isp")
        .or_else(|| extract_json_dot_path(&root, "organization"))
        .or_else(|| extract_json_dot_path(&root, "asn_organization"));
    let ip_type = extract_known_provider_ip_type(&root);
    Ok(IpFamilyObservation {
        ip,
        country,
        country_code,
        region,
        city,
        asn,
        org,
        ip_type,
        probed_at,
        provider_id: "ip_sb".to_owned(),
    })
}

fn parse_ipapico_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let root: serde_json::Value = parse_provider_json(body, "ipapi.co")?;
    if root.get("error").and_then(serde_json::Value::as_bool) == Some(true) {
        let message = extract_json_dot_path(&root, "message")
            .or_else(|| extract_json_dot_path(&root, "reason"))
            .unwrap_or_else(|| "ipapi.co probe returned failure".to_owned());
        return Err(message);
    }
    let ip = valid_provider_ip(extract_json_dot_path(&root, "ip"), "ipapi.co")?;
    let country = extract_json_dot_path(&root, "country_name");
    let country_code = provider_country_code(
        extract_json_dot_path(&root, "country_code"),
        extract_json_dot_path(&root, "country"),
    );
    let region = extract_json_dot_path(&root, "region");
    let city = extract_json_dot_path(&root, "city");
    let (asn, org) = provider_asn_org(
        extract_json_dot_path(&root, "asn")
            .as_deref()
            .and_then(normalize_asn_token),
        extract_json_dot_path(&root, "org"),
    );
    let ip_type = extract_known_provider_ip_type(&root);
    Ok(IpFamilyObservation {
        ip,
        country,
        country_code,
        region,
        city,
        asn,
        org,
        ip_type,
        probed_at,
        provider_id: "ipapi_co".to_owned(),
    })
}

fn parse_cloudflare_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let trace = parse_cloudflare_trace(body);
    let ip = trace
        .ip
        .filter(|value| value.parse::<IpAddr>().is_ok())
        .ok_or_else(|| "cloudflare trace missing valid ip".to_owned())?;
    Ok(IpFamilyObservation {
        ip,
        country: None,
        country_code: trace.loc,
        region: None,
        city: None,
        asn: None,
        org: None,
        ip_type: None,
        probed_at,
        provider_id: "cloudflare".to_owned(),
    })
}

fn parse_ipify_observation(body: &str, probed_at: i64) -> Result<IpFamilyObservation, String> {
    let ip = parse_ipify_body(body)
        .or_else(|| parse_plaintext_ip(body))
        .filter(|value| value.parse::<IpAddr>().is_ok())
        .ok_or_else(|| "ipify response missing valid ip".to_owned())?;
    Ok(IpFamilyObservation {
        ip,
        country: None,
        country_code: None,
        region: None,
        city: None,
        asn: None,
        org: None,
        ip_type: None,
        probed_at,
        provider_id: "ipify".to_owned(),
    })
}

fn probe_single_observation_endpoint<F>(
    client: &reqwest::blocking::Client,
    url: &str,
    provider_id: &str,
    deadline: Instant,
    redactor: &ProxyCredentialRedactor,
    parse: F,
) -> NodeIpProbeResult
where
    F: Fn(&str) -> Result<IpFamilyObservation, String>,
{
    match fetch_text_until_deadline(client, url, deadline, redactor).and_then(|body| parse(&body)) {
        Ok(obs) if obs.ip.parse::<Ipv6Addr>().is_ok() => NodeIpProbeResult {
            ipv4: None,
            ipv6: Some(obs),
            ipv4_error: None,
            ipv6_error: None,
            provider_id: provider_id.to_owned(),
        },
        Ok(obs) => NodeIpProbeResult {
            ipv4: Some(obs),
            ipv6: None,
            ipv4_error: None,
            ipv6_error: None,
            provider_id: provider_id.to_owned(),
        },
        Err(error) => NodeIpProbeResult {
            ipv4: None,
            ipv6: None,
            ipv4_error: Some(redactor.redact(&error)),
            ipv6_error: None,
            provider_id: provider_id.to_owned(),
        },
    }
}

fn probe_dual_family_observations<F4, F6>(
    provider_id: &str,
    probe_v4: F4,
    probe_v6: F6,
) -> NodeIpProbeResult
where
    F4: FnOnce() -> Result<IpFamilyObservation, String> + Send,
    F6: FnOnce() -> Result<IpFamilyObservation, String> + Send,
{
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(probe_v4);
        let v6_handle = scope.spawn(probe_v6);
        let v4 = v4_handle
            .join()
            .unwrap_or_else(|_| Err("IPv4 probe panicked".to_owned()));
        let v6 = v6_handle
            .join()
            .unwrap_or_else(|_| Err("IPv6 probe panicked".to_owned()));
        let (ipv4, ipv4_error) = match v4 {
            Ok(obs) => (Some(obs), None),
            Err(err) => (None, Some(err)),
        };
        let (ipv6, ipv6_error) = match v6 {
            Ok(obs) => (Some(obs), None),
            Err(err) => (None, Some(err)),
        };
        NodeIpProbeResult {
            ipv4,
            ipv6,
            ipv4_error,
            ipv6_error,
            provider_id: provider_id.to_owned(),
        }
    })
}

fn ipv6_probe_deadline(deadline: Instant) -> Instant {
    deadline.min(Instant::now() + IPV6_PROBE_MAX_TIMEOUT)
}

fn probe_cloudflare_observations(
    client: &reqwest::blocking::Client,
    deadline: Instant,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    let ipv6_deadline = ipv6_probe_deadline(deadline);
    probe_dual_family_observations(
        "cloudflare",
        || {
            let body = fetch_text_until_deadline(
                client,
                "https://1.1.1.1/cdn-cgi/trace",
                deadline,
                redactor,
            )?;
            let obs = parse_cloudflare_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv4Addr>().is_err() {
                return Err("no IPv4 address returned".to_owned());
            }
            Ok(obs)
        },
        || {
            let body = fetch_text_until_deadline(
                client,
                "https://[2606:4700:4700::1111]/cdn-cgi/trace",
                ipv6_deadline,
                redactor,
            )?;
            let obs = parse_cloudflare_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv6Addr>().is_err() {
                return Err("no IPv6 address returned".to_owned());
            }
            Ok(obs)
        },
    )
}

fn probe_ipsb_observations(
    client: &reqwest::blocking::Client,
    deadline: Instant,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    let ipv6_deadline = ipv6_probe_deadline(deadline);
    probe_dual_family_observations(
        "ip_sb",
        || {
            let body = fetch_text_until_deadline(
                client,
                "https://api-ipv4.ip.sb/geoip",
                deadline,
                redactor,
            )?;
            let obs = parse_ipsb_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv4Addr>().is_err() {
                return Err("no IPv4 address returned".to_owned());
            }
            Ok(obs)
        },
        || {
            let body = fetch_text_until_deadline(
                client,
                "https://api-ipv6.ip.sb/geoip",
                ipv6_deadline,
                redactor,
            )?;
            let obs = parse_ipsb_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv6Addr>().is_err() {
                return Err("no IPv6 address returned".to_owned());
            }
            Ok(obs)
        },
    )
}

fn probe_ipify_observations(
    client: &reqwest::blocking::Client,
    deadline: Instant,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    let ipv6_deadline = ipv6_probe_deadline(deadline);
    probe_dual_family_observations(
        "ipify",
        || {
            let body =
                fetch_text_until_deadline(client, "https://api4.ipify.org", deadline, redactor)?;
            let obs = parse_ipify_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv4Addr>().is_err() {
                return Err("no IPv4 address returned".to_owned());
            }
            Ok(obs)
        },
        || {
            let body = fetch_text_until_deadline(
                client,
                "https://api6.ipify.org",
                ipv6_deadline,
                redactor,
            )?;
            let obs = parse_ipify_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv6Addr>().is_err() {
                return Err("no IPv6 address returned".to_owned());
            }
            Ok(obs)
        },
    )
}

const AUTO_PROVIDER_MAX_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(6);

struct AutoProbeEndpoints<'a> {
    ipinfo_url: &'a str,
    ipwho_url: &'a str,
    cloudflare_v4_url: &'a str,
    ipify_v6_url: &'a str,
}

const DEFAULT_AUTO_PROBE_ENDPOINTS: AutoProbeEndpoints<'static> = AutoProbeEndpoints {
    ipinfo_url: "https://ipinfo.io/json",
    ipwho_url: "https://ipwho.is/",
    cloudflare_v4_url: "https://1.1.1.1/cdn-cgi/trace",
    ipify_v6_url: "https://api6.ipify.org?format=json",
};

fn proportional_attempt_deadline(
    deadline: Instant,
    providers_left: u32,
    max_attempt: Duration,
) -> Instant {
    let now = Instant::now();
    let remaining = deadline.saturating_duration_since(now);
    if providers_left <= 1 {
        return now + remaining;
    }
    let share = remaining / providers_left;
    now + share.min(max_attempt)
}

fn probe_auto_observations(
    client: &reqwest::blocking::Client,
    deadline: Instant,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    probe_auto_observations_with_endpoints(
        client,
        &DEFAULT_AUTO_PROBE_ENDPOINTS,
        deadline,
        AUTO_PROVIDER_MAX_ATTEMPT_TIMEOUT,
        probed_at,
        redactor,
    )
}

fn probe_auto_observations_with_endpoints(
    client: &reqwest::blocking::Client,
    endpoints: &AutoProbeEndpoints<'_>,
    deadline: Instant,
    max_attempt_timeout: Duration,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    let ipv6_deadline = ipv6_probe_deadline(deadline);
    std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| {
            let mut retained_v6: Option<IpFamilyObservation> = None;
            let mut last_error: Option<String> = None;

            type AutoProbeParser = fn(&str, i64) -> Result<IpFamilyObservation, String>;
            let attempts: [(&str, AutoProbeParser); 3] = [
                (endpoints.ipinfo_url, parse_ipinfo_observation),
                (endpoints.ipwho_url, parse_ipwho_observation),
                (endpoints.cloudflare_v4_url, parse_cloudflare_observation),
            ];

            for (idx, (url, parse_fn)) in attempts.into_iter().enumerate() {
                if deadline.saturating_duration_since(Instant::now()).is_zero() {
                    last_error.get_or_insert_with(|| ERROR_TIMEOUT.into());
                    break;
                }
                let providers_left = (attempts.len() - idx) as u32;
                let attempt_deadline =
                    proportional_attempt_deadline(deadline, providers_left, max_attempt_timeout);
                match fetch_text_until_deadline(client, url, attempt_deadline, redactor)
                    .and_then(|body| parse_fn(&body, probed_at))
                {
                    Ok(obs) if obs.ip.parse::<Ipv4Addr>().is_ok() => {
                        return (Ok(obs), retained_v6);
                    }
                    Ok(obs) if obs.ip.parse::<Ipv6Addr>().is_ok() => {
                        retained_v6.get_or_insert(obs);
                        last_error = Some("no IPv4 address returned".to_owned());
                    }
                    Ok(_) => {
                        last_error = Some("no IPv4 address returned".to_owned());
                    }
                    Err(err) => {
                        last_error = Some(err);
                    }
                }
            }

            (
                Err(last_error.unwrap_or_else(|| "no IPv4 address returned".to_owned())),
                retained_v6,
            )
        });

        let v6_handle = scope.spawn(|| {
            let body =
                fetch_text_until_deadline(client, endpoints.ipify_v6_url, ipv6_deadline, redactor)?;
            let obs = parse_ipify_observation(&body, probed_at)?;
            if obs.ip.parse::<Ipv6Addr>().is_err() {
                return Err("no IPv6 address returned".to_owned());
            }
            Ok(obs)
        });

        let (v4_result, retained_v6) = v4_handle
            .join()
            .unwrap_or_else(|_| (Err("IPv4 probe panicked".to_owned()), None));
        let v6_result = v6_handle
            .join()
            .unwrap_or_else(|_| Err("IPv6 probe panicked".to_owned()));

        let (ipv4, ipv4_error) = match v4_result {
            Ok(obs) => (Some(obs), None),
            Err(err) => (None, Some(err)),
        };
        let (ipv6, ipv6_error) = match (v6_result, retained_v6) {
            (Ok(obs), Some(rich)) if rich.ip == obs.ip => (Some(rich), None),
            (Ok(obs), _) => (Some(obs), None),
            (Err(_), Some(fallback_v6)) => (Some(fallback_v6), None),
            (Err(err), None) => (None, Some(err)),
        };

        NodeIpProbeResult {
            ipv4,
            ipv6,
            ipv4_error,
            ipv6_error,
            provider_id: "auto".to_owned(),
        }
    })
}

fn probe_custom_observations(
    client: &reqwest::blocking::Client,
    provider: &IpProviderSettings,
    deadline: Instant,
    probed_at: i64,
    redactor: &ProxyCredentialRedactor,
) -> NodeIpProbeResult {
    let custom = &provider.custom;
    let v4_url = custom.ipv4_url.trim();
    let v6_url = custom.ipv6_url.trim();
    let format = custom.format;
    let mapping = &custom.mapping;

    if v6_url.is_empty() {
        return probe_single_observation_endpoint(
            client,
            v4_url,
            "custom",
            deadline,
            redactor,
            |body| parse_custom_observation(body, format, mapping, "custom", probed_at),
        );
    }

    probe_dual_family_observations(
        "custom",
        || {
            let body = fetch_text_until_deadline(client, v4_url, deadline, redactor)?;
            let obs = parse_custom_observation(&body, format, mapping, "custom", probed_at)?;
            if obs.ip.parse::<Ipv4Addr>().is_err() {
                return Err("no IPv4 address returned".to_owned());
            }
            Ok(obs)
        },
        || {
            let body = fetch_text_until_deadline(client, v6_url, deadline, redactor)?;
            let obs = parse_custom_observation(&body, format, mapping, "custom", probed_at)?;
            if obs.ip.parse::<Ipv6Addr>().is_err() {
                return Err("no IPv6 address returned".to_owned());
            }
            Ok(obs)
        },
    )
}

fn route_tag_for(kind: SiteRouteKind) -> String {
    match kind {
        SiteRouteKind::Direct => "DIRECT".into(),
        SiteRouteKind::Proxy => "PROXY".into(),
        SiteRouteKind::Tailscale => "TAILSCALE".into(),
        SiteRouteKind::Rule | SiteRouteKind::Unknown => "RULE".into(),
    }
}

fn client_for_verge_proxy(
    proxy_url: Option<&str>,
    core_running: bool,
) -> Result<reqwest::blocking::Client, String> {
    if !core_running {
        return Err(ERROR_PROXY_UNAVAILABLE.into());
    }
    let Some(proxy_url) = proxy_url else {
        return Err(ERROR_PROXY_UNAVAILABLE.into());
    };
    build_proxy_client(proxy_url, PROBE_TIMEOUT)
}

pub const MULTI_SOURCE_NAMES: [&str; 4] = ["Cloudflare", "IPinfo.io", "ip.sb", "DNS"];

pub fn probe_single_multi_source(
    source_name: &str,
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> MultiSourceProbe {
    match source_name {
        "Cloudflare" => {
            let route = classify_route(rules, proxies, mode, "www.cloudflare.com");
            let route_tag = route_tag_for(route.route_kind);
            let client = match client_for_verge_proxy(proxy_url, core_running) {
                Ok(client) => client,
                Err(error) => {
                    return MultiSourceProbe {
                        name: "Cloudflare".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    };
                }
            };
            match fetch_text(&client, "https://1.1.1.1/cdn-cgi/trace") {
                Ok((body, rtt)) => {
                    let trace = parse_cloudflare_trace(&body);
                    MultiSourceProbe {
                        name: "Cloudflare".into(),
                        ip: trace.ip,
                        location: trace.loc,
                        colo: trace.colo,
                        route_tag,
                        latency_ms: Some(rtt),
                        error: None,
                    }
                }
                Err(error) => MultiSourceProbe {
                    name: "Cloudflare".into(),
                    route_tag,
                    error: Some(error),
                    ..MultiSourceProbe::default()
                },
            }
        }
        "IPinfo.io" => {
            let route = classify_route(rules, proxies, mode, "ipinfo.io");
            let route_tag = route_tag_for(route.route_kind);
            let client = match client_for_verge_proxy(proxy_url, core_running) {
                Ok(client) => client,
                Err(error) => {
                    return MultiSourceProbe {
                        name: "IPinfo.io".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    };
                }
            };
            match fetch_text(&client, "https://ipinfo.io/json") {
                Ok((body, rtt)) => match parse_ipinfo_json(&body) {
                    Ok(info) => MultiSourceProbe {
                        name: "IPinfo.io".into(),
                        ip: Some(info.ip),
                        location: info.country_code,
                        colo: None,
                        route_tag,
                        latency_ms: Some(rtt),
                        error: None,
                    },
                    Err(error) => MultiSourceProbe {
                        name: "IPinfo.io".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    },
                },
                Err(error) => MultiSourceProbe {
                    name: "IPinfo.io".into(),
                    route_tag,
                    error: Some(error),
                    ..MultiSourceProbe::default()
                },
            }
        }
        "ip.sb" => {
            let route = classify_route(rules, proxies, mode, "api.ip.sb");
            let route_tag = route_tag_for(route.route_kind);
            let client = match client_for_verge_proxy(proxy_url, core_running) {
                Ok(client) => client,
                Err(error) => {
                    return MultiSourceProbe {
                        name: "ip.sb".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    };
                }
            };
            match fetch_text(&client, "https://api.ip.sb/geoip") {
                Ok((body, rtt)) => match parse_ipsb_json(&body) {
                    Ok(info) => MultiSourceProbe {
                        name: "ip.sb".into(),
                        ip: Some(info.ip),
                        location: info.country_code,
                        colo: None,
                        route_tag,
                        latency_ms: Some(rtt),
                        error: None,
                    },
                    Err(error) => MultiSourceProbe {
                        name: "ip.sb".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    },
                },
                Err(error) => MultiSourceProbe {
                    name: "ip.sb".into(),
                    route_tag,
                    error: Some(error),
                    ..MultiSourceProbe::default()
                },
            }
        }
        "DNS" => {
            let route = classify_route(rules, proxies, mode, "cloudflare-dns.com");
            let route_tag = route_tag_for(route.route_kind);
            let client = match client_for_verge_proxy(proxy_url, core_running) {
                Ok(client) => client,
                Err(error) => {
                    return MultiSourceProbe {
                        name: "DNS".into(),
                        route_tag,
                        error: Some(error),
                        ..MultiSourceProbe::default()
                    };
                }
            };
            match fetch_text(&client, "https://cloudflare-dns.com/cdn-cgi/trace") {
                Ok((body, rtt)) => {
                    let trace = parse_cloudflare_trace(&body);
                    MultiSourceProbe {
                        name: "DNS".into(),
                        ip: None,
                        location: None,
                        colo: trace.colo,
                        route_tag,
                        latency_ms: Some(rtt),
                        error: None,
                    }
                }
                Err(error) => MultiSourceProbe {
                    name: "DNS".into(),
                    route_tag,
                    error: Some(error),
                    ..MultiSourceProbe::default()
                },
            }
        }
        other => MultiSourceProbe {
            name: other.to_owned(),
            route_tag: "RULE".into(),
            error: Some("Unknown source".into()),
            ..MultiSourceProbe::default()
        },
    }
}

pub fn probe_multi_source(
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> Vec<MultiSourceProbe> {
    std::thread::scope(|scope| {
        // Spawn every probe before joining any of them.
        let handles = MULTI_SOURCE_NAMES.map(|name| {
            let handle = scope.spawn(move || {
                probe_single_multi_source(name, proxy_url, core_running, rules, proxies, mode)
            });
            (name, handle)
        });

        handles
            .into_iter()
            .map(|(name, handle)| {
                handle.join().unwrap_or_else(|_| MultiSourceProbe {
                    name: name.into(),
                    route_tag: "RULE".into(),
                    error: Some("Probe failed".into()),
                    ..MultiSourceProbe::default()
                })
            })
            .collect()
    })
}

pub fn probe_http_latency(
    client: &reqwest::blocking::Client,
    url: &str,
) -> Result<(u16, u32), String> {
    probe_http_latency_with_timeout(client, url, PROBE_TIMEOUT)
}

pub(crate) fn probe_http_latency_with_timeout(
    client: &reqwest::blocking::Client,
    url: &str,
    timeout: Duration,
) -> Result<(u16, u32), String> {
    let (code, rtt, _) = probe_http_latency_detailed_with_timeout(client, url, timeout)?;
    Ok((code, rtt))
}

fn probe_http_latency_detailed_with_timeout(
    client: &reqwest::blocking::Client,
    url: &str,
    timeout: Duration,
) -> Result<(u16, u32, Option<String>), String> {
    let started = Instant::now();
    let deadline = started + timeout;
    let head_response = client
        .head(url)
        .timeout(timeout)
        .send()
        .map_err(sanitize_reqwest_error)?;
    let status = head_response.status();
    let code = status.as_u16();
    let final_host = head_response.url().host_str().map(str::to_owned);
    drop(head_response);
    if matches!(code, 405 | 501) {
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
        else {
            return Err(ERROR_TIMEOUT.into());
        };
        let fallback_start = Instant::now();
        let get_response = client
            .get(url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .timeout(remaining)
            .send()
            .map_err(sanitize_reqwest_error)?;
        let fallback_code = get_response.status().as_u16();
        let fallback_host = get_response.url().host_str().map(str::to_owned);
        let rtt = elapsed_ms(fallback_start);
        drop(get_response);
        return Ok((fallback_code, rtt, fallback_host));
    }
    let rtt = elapsed_ms(started);
    Ok((code, rtt, final_host))
}

fn fetch_live_mihomo_connections() -> Option<Vec<Connection>> {
    #[cfg(all(unix, not(test)))]
    {
        let socket = crate::config::DataPaths::new(crate::daemon::data_directory().ok()?)
            .mihomo_control_socket();
        if !socket.exists() {
            return None;
        }
        let transport =
            crate::mihomo::TcpControllerTransport::unix(socket, Duration::from_millis(600)).ok()?;
        let snapshot = crate::mihomo::MihomoClient::new(transport)
            .connections()
            .ok()?;
        Some(snapshot.connections)
    }
    #[cfg(not(all(unix, not(test))))]
    {
        None
    }
}

pub fn probe_site(
    site: &NetworkTestSite,
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> SingleSiteProbeSample {
    let client = client_for_verge_proxy(proxy_url, core_running);
    probe_site_with_client(site, &client, rules, proxies, mode)
}

fn probe_site_with_client(
    site: &NetworkTestSite,
    client: &Result<reqwest::blocking::Client, String>,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> SingleSiteProbeSample {
    let resolved = classify_route(rules, proxies, mode, &site.url);
    let result = client
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|client| probe_http_latency(client, &site.url));
    match result {
        Ok((code, rtt)) if code < 500 => SingleSiteProbeSample {
            site_id: site.id.clone(),
            latency_ms: Some(rtt),
            ok: true,
            error: None,
            route_kind: resolved.route_kind,
            route_label: resolved.route_label,
        },
        Ok((code, rtt)) => SingleSiteProbeSample {
            site_id: site.id.clone(),
            latency_ms: Some(rtt),
            ok: false,
            error: Some(format!("HTTP {code}")),
            route_kind: resolved.route_kind,
            route_label: resolved.route_label,
        },
        Err(error) => SingleSiteProbeSample {
            site_id: site.id.clone(),
            latency_ms: None,
            ok: false,
            error: Some(error),
            route_kind: resolved.route_kind,
            route_label: resolved.route_label,
        },
    }
}

pub fn probe_sites_batch_with_callback<F>(
    sites: &[NetworkTestSite],
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
    on_sample: F,
) where
    F: Fn(SingleSiteProbeSample) + Sync,
{
    if sites.is_empty() {
        return;
    }
    let client = client_for_verge_proxy(proxy_url, core_running);
    let worker_count = sites.len().min(MAX_SITE_PROBE_CONCURRENCY);
    let next_index = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let index = next_index.fetch_add(1, Ordering::Relaxed);
                    let Some(site) = sites.get(index) else {
                        break;
                    };
                    let sample = probe_site_with_client(site, &client, rules, proxies, mode);
                    on_sample(sample);
                }
            });
        }
    });
}

pub fn normalize_probe_url(raw_target: &str) -> Result<String, String> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err("Target must be a non-empty domain or URL".into());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let parsed = url::Url::parse(trimmed).map_err(|_| "Invalid URL".to_owned())?;
        if parsed.host_str().is_none_or(str::is_empty) {
            return Err("Target URL is missing a host".into());
        }
        return Ok(trimmed.to_owned());
    }
    let (normalized, kind) =
        crate::domain::parse_explain_target(trimmed).map_err(|error| error.message)?;
    match kind {
        crate::domain::ExplainTargetKind::IpV6 => Ok(format!("https://[{normalized}]")),
        _ => Ok(format!("https://{normalized}")),
    }
}

pub fn probe_route(
    raw_target: &str,
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> RouteProbeResult {
    let probe_url = match normalize_probe_url(raw_target) {
        Ok(url) => url,
        Err(error) => {
            return RouteProbeResult {
                target: raw_target.trim().to_owned(),
                matched_rule: "—".into(),
                outbound_chain: "—".into(),
                route_kind: SiteRouteKind::Unknown,
                status_code: None,
                latency_ms: None,
                error: Some(error),
            };
        }
    };

    let resolved = classify_route(rules, proxies, mode, &probe_url);
    let client = match client_for_verge_proxy(proxy_url, core_running) {
        Ok(client) => client,
        Err(error) => {
            return RouteProbeResult {
                target: resolved.normalized_target,
                matched_rule: resolved.matched_rule,
                outbound_chain: resolved.outbound_chain,
                route_kind: resolved.route_kind,
                status_code: None,
                latency_ms: None,
                error: Some(error),
            };
        }
    };

    match probe_http_latency_detailed_with_timeout(&client, &probe_url, PROBE_TIMEOUT) {
        Ok((code, rtt, final_host)) => {
            let mut result = RouteProbeResult {
                target: resolved.normalized_target,
                matched_rule: resolved.matched_rule,
                outbound_chain: resolved.outbound_chain,
                route_kind: resolved.route_kind,
                status_code: Some(code),
                latency_ms: Some(rtt),
                error: (code >= 500).then(|| format!("HTTP {code}")),
            };
            if core_running
                && !result.has_deterministic_chain()
                && let Some(connections) = fetch_live_mihomo_connections()
            {
                result.enrich_from_connections(&connections, proxies, final_host.as_deref());
            }
            drop(client);
            result
        }
        Err(error) => RouteProbeResult {
            target: resolved.normalized_target,
            matched_rule: resolved.matched_rule,
            outbound_chain: resolved.outbound_chain,
            route_kind: resolved.route_kind,
            status_code: None,
            latency_ms: None,
            error: Some(error),
        },
    }
}

const MAX_LOCAL_DNS_SERVERS: usize = 3;

fn is_benchmarking_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 198 && (b == 18 || b == 19)
}

pub fn is_usable_local_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && !is_benchmarking_ipv4(ip)
}

pub fn is_usable_local_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
    let is_ipv4_mapped = segments[..6] == [0, 0, 0, 0, 0, 0xffff];
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !is_link_local
        && !is_ipv4_mapped
}

fn probe_local_ipv4(target: &str) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

fn detect_local_ipv4() -> Option<Ipv4Addr> {
    let mut fallback = None;
    for target in [
        "1.1.1.1:80",
        "223.5.5.5:80",
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
    ] {
        if let Some(ip) = probe_local_ipv4(target)
            && is_usable_local_ipv4(ip)
        {
            if ip.is_private() {
                return Some(ip);
            }
            if fallback.is_none() {
                fallback = Some(ip);
            }
        }
    }
    fallback
}

fn probe_local_ipv6(target: &str) -> Option<Ipv6Addr> {
    let socket = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V6(ip) => Some(ip),
        IpAddr::V4(_) => None,
    }
}

fn detect_local_ipv6() -> Option<Ipv6Addr> {
    for target in ["[2606:4700:4700::1111]:80", "[2400:3200::1]:80"] {
        if let Some(ip) = probe_local_ipv6(target)
            && is_usable_local_ipv6(ip)
        {
            return Some(ip);
        }
    }
    None
}

pub fn parse_resolv_conf_nameservers(content: &str) -> Vec<String> {
    let mut servers = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.split(['#', ';']).next().unwrap_or("").trim();
        let mut tokens = line.split_whitespace();
        let Some(directive) = tokens.next() else {
            continue;
        };
        if !directive.eq_ignore_ascii_case("nameserver") {
            continue;
        }
        let Some(raw_addr) = tokens.next() else {
            continue;
        };
        let addr_part = raw_addr.split('%').next().unwrap_or("");
        if addr_part.parse::<IpAddr>().is_err() {
            continue;
        }
        if !servers.iter().any(|existing| existing == raw_addr) {
            servers.push(raw_addr.to_owned());
            if servers.len() >= MAX_LOCAL_DNS_SERVERS {
                break;
            }
        }
    }
    servers
}

pub fn parse_ifconfig_interface_ips(output: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let mut ipv4_private = None;
    let mut ipv4_fallback = None;
    let mut ipv6_preferred = None;
    let mut ipv6_deprecated = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        let mut tokens = trimmed.split_whitespace();
        let Some(kind) = tokens.next() else {
            continue;
        };
        let Some(raw_addr) = tokens.next() else {
            continue;
        };
        let addr_part = raw_addr.split('%').next().unwrap_or("");
        match kind {
            "inet" => {
                if let Ok(ip) = addr_part.parse::<Ipv4Addr>()
                    && is_usable_local_ipv4(ip)
                {
                    if ip.is_private() && ipv4_private.is_none() {
                        ipv4_private = Some(ip);
                    } else if ipv4_fallback.is_none() {
                        ipv4_fallback = Some(ip);
                    }
                }
            }
            "inet6" => {
                if let Ok(ip) = addr_part.parse::<Ipv6Addr>()
                    && is_usable_local_ipv6(ip)
                {
                    let is_deprecated = tokens.any(|tok| tok.eq_ignore_ascii_case("deprecated"));
                    if !is_deprecated && ipv6_preferred.is_none() {
                        ipv6_preferred = Some(ip);
                    } else if ipv6_deprecated.is_none() {
                        ipv6_deprecated = Some(ip);
                    }
                }
            }
            _ => {}
        }
    }

    (
        ipv4_private.or(ipv4_fallback),
        ipv6_preferred.or(ipv6_deprecated),
    )
}

fn flush_ifconfig_interface(
    name: Option<String>,
    flags_raw: &str,
    body: &str,
    out: &mut Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)>,
) {
    let Some(name) = name else {
        return;
    };
    if name.is_empty() || name == "lo" || name == "lo0" {
        return;
    }
    let flags: Vec<&str> = flags_raw.split(',').map(str::trim).collect();
    let is_up = flags.iter().any(|flag| flag.eq_ignore_ascii_case("UP"));
    let is_loopback = flags
        .iter()
        .any(|flag| flag.eq_ignore_ascii_case("LOOPBACK"));
    if !is_up || is_loopback {
        return;
    }
    let is_inactive = body
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("status: inactive"));
    if is_inactive {
        return;
    }
    let (v4, v6) = parse_ifconfig_interface_ips(body);
    if v4.is_some() || v6.is_some() {
        out.push((name, v4, v6));
    }
}

pub fn parse_ifconfig_all_interfaces(
    output: &str,
) -> Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)> {
    let mut interfaces = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_flags = String::new();
    let mut current_body = String::new();

    for raw_line in output.lines() {
        if !raw_line.starts_with(char::is_whitespace)
            && let Some((name, rest)) = raw_line.split_once(':')
            && !name.trim().is_empty()
        {
            flush_ifconfig_interface(
                current_name.take(),
                &current_flags,
                &current_body,
                &mut interfaces,
            );
            current_name = Some(name.trim().to_owned());
            current_flags = rest
                .split_once('<')
                .and_then(|(_, after)| after.split_once('>'))
                .map(|(inside, _)| inside.to_owned())
                .unwrap_or_default();
            current_body.clear();
            continue;
        }
        if current_name.is_some() {
            current_body.push_str(raw_line);
            current_body.push('\n');
        }
    }
    flush_ifconfig_interface(
        current_name.take(),
        &current_flags,
        &current_body,
        &mut interfaces,
    );
    interfaces
}

pub fn parse_linux_ip_addr_output(
    output: &str,
) -> Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)> {
    struct Acc {
        name: String,
        ipv4_private: Option<Ipv4Addr>,
        ipv4_fallback: Option<Ipv4Addr>,
        ipv6_preferred: Option<Ipv6Addr>,
        ipv6_deprecated: Option<Ipv6Addr>,
    }

    let mut entries: Vec<Acc> = Vec::new();
    for raw_line in output.lines() {
        let mut tokens = raw_line.split_whitespace();
        let Some(_index) = tokens.next() else {
            continue;
        };
        let Some(raw_name) = tokens.next() else {
            continue;
        };
        let name = raw_name.split('@').next().unwrap_or(raw_name).trim();
        if name.is_empty() || name == "lo" {
            continue;
        }
        let Some(family) = tokens.next() else {
            continue;
        };
        let Some(cidr) = tokens.next() else {
            continue;
        };
        let addr_part = cidr.split('/').next().unwrap_or("");
        let pos = match entries.iter().position(|entry| entry.name == name) {
            Some(index) => index,
            None => {
                entries.push(Acc {
                    name: name.to_owned(),
                    ipv4_private: None,
                    ipv4_fallback: None,
                    ipv6_preferred: None,
                    ipv6_deprecated: None,
                });
                entries.len() - 1
            }
        };
        let acc = &mut entries[pos];
        match family {
            "inet" => {
                if let Ok(ip) = addr_part.parse::<Ipv4Addr>()
                    && is_usable_local_ipv4(ip)
                {
                    if ip.is_private() && acc.ipv4_private.is_none() {
                        acc.ipv4_private = Some(ip);
                    } else if acc.ipv4_fallback.is_none() {
                        acc.ipv4_fallback = Some(ip);
                    }
                }
            }
            "inet6" => {
                if let Ok(ip) = addr_part.parse::<Ipv6Addr>()
                    && is_usable_local_ipv6(ip)
                {
                    let is_deprecated = tokens.any(|tok| tok.eq_ignore_ascii_case("deprecated"));
                    if !is_deprecated && acc.ipv6_preferred.is_none() {
                        acc.ipv6_preferred = Some(ip);
                    } else if acc.ipv6_deprecated.is_none() {
                        acc.ipv6_deprecated = Some(ip);
                    }
                }
            }
            _ => {}
        }
    }

    entries
        .into_iter()
        .filter_map(|acc| {
            let v4 = acc.ipv4_private.or(acc.ipv4_fallback);
            let v6 = acc.ipv6_preferred.or(acc.ipv6_deprecated);
            (v4.is_some() || v6.is_some()).then_some((acc.name, v4, v6))
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn detect_all_interfaces_macos() -> Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)> {
    let Ok(output) = std::process::Command::new("/sbin/ifconfig").output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_ifconfig_all_interfaces(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(target_os = "linux")]
fn detect_all_interfaces_linux() -> Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)> {
    let Ok(output) = std::process::Command::new("ip")
        .args(["-o", "addr", "show", "up"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_linux_ip_addr_output(&String::from_utf8_lossy(&output.stdout))
}

#[derive(Default)]
struct ScutilResolverBlock {
    scoped_section: bool,
    has_domain: bool,
    interface: Option<String>,
    nameservers: Vec<String>,
}

fn push_unique_nameserver(servers: &mut Vec<String>, raw_addr: &str) {
    let trimmed = raw_addr.trim();
    let addr_part = trimmed.split('%').next().unwrap_or("");
    if addr_part.parse::<IpAddr>().is_err() {
        return;
    }
    if servers.len() < MAX_LOCAL_DNS_SERVERS && !servers.iter().any(|existing| existing == trimmed)
    {
        servers.push(trimmed.to_owned());
    }
}

fn parse_scutil_resolver_blocks(output: &str) -> Vec<ScutilResolverBlock> {
    let mut blocks: Vec<ScutilResolverBlock> = Vec::new();
    let mut in_scoped_section = false;
    let mut current: Option<ScutilResolverBlock> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("DNS configuration") {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            in_scoped_section = trimmed.to_ascii_lowercase().contains("scoped");
            continue;
        }
        if trimmed.starts_with("resolver #") {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(ScutilResolverBlock {
                scoped_section: in_scoped_section,
                ..ScutilResolverBlock::default()
            });
            continue;
        }
        let Some(block) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.starts_with("nameserver[") {
            push_unique_nameserver(&mut block.nameservers, value);
        } else if key == "domain" && !value.is_empty() {
            block.has_domain = true;
        } else if key == "if_index"
            && let Some(iface) = value
                .split('(')
                .nth(1)
                .and_then(|part| part.split(')').next())
                .map(str::trim)
                .filter(|iface| !iface.is_empty())
        {
            block.interface = Some(iface.to_owned());
        }
    }
    if let Some(block) = current {
        blocks.push(block);
    }
    blocks
}

fn find_scutil_dns_for_interface(
    blocks: &[ScutilResolverBlock],
    iface: &str,
) -> Option<Vec<String>> {
    // Prefer a default (non-domain-specific) resolver matching the interface:
    // check the scoped section first (accurate even when TUN hijacks resolver #1), then main.
    for scoped_first in [true, false] {
        if let Some(block) = blocks.iter().find(|b| {
            b.scoped_section == scoped_first
                && !b.has_domain
                && !b.nameservers.is_empty()
                && b.interface.as_deref() == Some(iface)
        }) {
            return Some(block.nameservers.clone());
        }
    }
    None
}

pub fn parse_scutil_dns_for_interface(output: &str, interface: &str) -> Vec<String> {
    let iface = interface.trim();
    if iface.is_empty() {
        return Vec::new();
    }
    let blocks = parse_scutil_resolver_blocks(output);
    find_scutil_dns_for_interface(&blocks, iface).unwrap_or_default()
}

pub fn parse_scutil_dns_nameservers(output: &str, primary_interface: Option<&str>) -> Vec<String> {
    let blocks = parse_scutil_resolver_blocks(output);

    if let Some(iface) = primary_interface.map(str::trim).filter(|s| !s.is_empty())
        && let Some(servers) = find_scutil_dns_for_interface(&blocks, iface)
    {
        return servers;
    }

    // Otherwise prefer the first default (non-domain) resolver block in the main section,
    // then any scoped default block, then collect unique nameservers across all blocks.
    if let Some(block) = blocks
        .iter()
        .find(|b| !b.scoped_section && !b.has_domain && !b.nameservers.is_empty())
    {
        return block.nameservers.clone();
    }
    if let Some(block) = blocks
        .iter()
        .find(|b| !b.has_domain && !b.nameservers.is_empty())
    {
        return block.nameservers.clone();
    }

    let mut fallback = Vec::new();
    for block in &blocks {
        for ns in &block.nameservers {
            push_unique_nameserver(&mut fallback, ns);
            if fallback.len() >= MAX_LOCAL_DNS_SERVERS {
                return fallback;
            }
        }
    }
    fallback
}

#[cfg(target_os = "macos")]
fn read_scutil_dns_raw_macos() -> String {
    let Ok(output) = std::process::Command::new("/usr/sbin/scutil")
        .arg("--dns")
        .output()
    else {
        return String::new();
    };
    if !output.status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn read_resolv_conf_dns_servers(primary_interface: Option<&str>) -> Vec<String> {
    #[cfg(unix)]
    {
        let _ = primary_interface;
        std::fs::read_to_string("/etc/resolv.conf")
            .map(|content| parse_resolv_conf_nameservers(&content))
            .unwrap_or_default()
    }
    #[cfg(windows)]
    {
        read_windows_dns_servers(primary_interface)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = primary_interface;
        Vec::new()
    }
}

#[cfg(windows)]
fn read_windows_dns_servers(primary_interface: Option<&str>) -> Vec<String> {
    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    const IF_OPER_STATUS_UP: i32 = 1;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

    let mut size: u32 = 16 * 1024;
    let mut buffer = vec![0u8; size as usize];
    let mut rc = unsafe {
        GetAdaptersAddresses(
            u32::from(AF_UNSPEC),
            GAA_FLAG_INCLUDE_GATEWAYS,
            std::ptr::null(),
            buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
            &raw mut size,
        )
    };
    if rc == ERROR_BUFFER_OVERFLOW && size > 0 && size <= 4 * 1024 * 1024 {
        buffer.resize(size as usize, 0);
        rc = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC),
                GAA_FLAG_INCLUDE_GATEWAYS,
                std::ptr::null(),
                buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                &raw mut size,
            )
        };
    }
    if rc != 0 {
        return Vec::new();
    }

    // Prefer the explicitly resolved primary interface when provided; otherwise pick the
    // active non-loopback adapter with a default gateway and lowest metric so virtual/VPN
    // adapters do not pollute the primary interface's DNS list.
    let mut best_adapter: Option<(bool, bool, u32, *const IP_ADAPTER_ADDRESSES_LH)> = None;
    let mut scan = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !scan.is_null() {
        let adapter = unsafe { &*scan };
        let current = scan;
        scan = adapter.Next;
        if adapter.OperStatus != IF_OPER_STATUS_UP
            || adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK
            || adapter.FirstDnsServerAddress.is_null()
        {
            continue;
        }
        let matches_primary = primary_interface.is_some_and(|expected| {
            !adapter.FriendlyName.is_null() && {
                let mut len = 0usize;
                unsafe {
                    while *adapter.FriendlyName.add(len) != 0 && len < 512 {
                        len += 1;
                    }
                    String::from_utf16_lossy(std::slice::from_raw_parts(adapter.FriendlyName, len))
                        .eq_ignore_ascii_case(expected)
                }
            }
        });
        let has_gateway = !adapter.FirstGatewayAddress.is_null();
        let metric = adapter.Ipv4Metric.min(adapter.Ipv6Metric);
        let better = match best_adapter {
            None => true,
            Some((prev_match, prev_gw, prev_metric, _)) => {
                (matches_primary && !prev_match)
                    || (matches_primary == prev_match
                        && ((has_gateway && !prev_gw)
                            || (has_gateway == prev_gw && metric < prev_metric)))
            }
        };
        if better {
            best_adapter = Some((matches_primary, has_gateway, metric, current));
        }
    }

    let mut servers = Vec::new();
    let Some((_, _, _, chosen)) = best_adapter else {
        return servers;
    };
    {
        let adapter = unsafe { &*chosen };
        let mut dns = adapter.FirstDnsServerAddress;
        while !dns.is_null() {
            let entry = unsafe { &*dns };
            dns = entry.Next;
            let sockaddr = entry.Address.lpSockaddr;
            if sockaddr.is_null() {
                continue;
            }
            let family = unsafe { (*sockaddr).sa_family };
            let ip_str = if family == AF_INET {
                let sin = unsafe { &*(sockaddr.cast::<SOCKADDR_IN>()) };
                let octets = unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes();
                Some(Ipv4Addr::from(octets).to_string())
            } else if family == AF_INET6 {
                let sin6 = unsafe { &*(sockaddr.cast::<SOCKADDR_IN6>()) };
                let octets = unsafe { sin6.sin6_addr.u.Byte };
                let addr = Ipv6Addr::from(octets);
                // Ignore Windows legacy site-local placeholder DNS fec0:0:0:ffff::*
                let segments = addr.segments();
                if segments[0] == 0xfec0
                    && segments[1] == 0
                    && segments[2] == 0
                    && segments[3] == 0xffff
                {
                    None
                } else {
                    Some(addr.to_string())
                }
            } else {
                None
            };
            if let Some(ip) = ip_str
                && !servers.contains(&ip)
            {
                servers.push(ip);
            }
        }
    }
    servers
}

pub fn collect_local_network_info() -> LocalNetworkSnapshot {
    use crate::platform::{MacNetworkContextProvider, NetworkContextProvider as _};

    let context = MacNetworkContextProvider.current();
    let primary_interface = context.primary_interface;
    let fallback_service = context.primary_service;
    let wifi_ssid = context.wifi_ssid;

    #[cfg(target_os = "macos")]
    let (raw_interfaces, scutil_raw) = (detect_all_interfaces_macos(), read_scutil_dns_raw_macos());
    #[cfg(target_os = "linux")]
    let raw_interfaces = detect_all_interfaces_linux();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let raw_interfaces: Vec<(String, Option<Ipv4Addr>, Option<Ipv6Addr>)> = Vec::new();

    let resolv_dns = read_resolv_conf_dns_servers(primary_interface.as_deref());
    let fallback_v4 = detect_local_ipv4();
    let fallback_v6 = detect_local_ipv6();

    let mut interfaces: Vec<LocalNetworkInterface> = raw_interfaces
        .into_iter()
        .map(|(name, v4, v6)| {
            let is_primary = primary_interface.as_deref() == Some(name.as_str());
            #[cfg(target_os = "macos")]
            let dns_servers = if is_primary {
                let servers = parse_scutil_dns_nameservers(&scutil_raw, Some(&name));
                if servers.is_empty() {
                    resolv_dns.clone()
                } else {
                    servers
                }
            } else {
                parse_scutil_dns_for_interface(&scutil_raw, &name)
            };
            #[cfg(not(target_os = "macos"))]
            let dns_servers = if is_primary {
                resolv_dns.clone()
            } else {
                Vec::new()
            };
            LocalNetworkInterface {
                name,
                wifi_ssid: if is_primary { wifi_ssid.clone() } else { None },
                lan_ipv4: v4.map(|ip| ip.to_string()),
                local_ipv6: v6.map(|ip| ip.to_string()),
                dns_servers,
                is_primary,
            }
        })
        .collect();

    if let Some(primary_pos) = interfaces.iter().position(|iface| iface.is_primary) {
        if primary_pos != 0 {
            let primary = interfaces.remove(primary_pos);
            interfaces.insert(0, primary);
        }
    } else if let Some(primary_name) = primary_interface.clone() {
        #[cfg(target_os = "macos")]
        let primary_dns = {
            let servers = parse_scutil_dns_nameservers(&scutil_raw, Some(&primary_name));
            if servers.is_empty() {
                resolv_dns
            } else {
                servers
            }
        };
        #[cfg(not(target_os = "macos"))]
        let primary_dns = resolv_dns;

        interfaces.insert(
            0,
            LocalNetworkInterface {
                name: primary_name,
                wifi_ssid: wifi_ssid.clone(),
                lan_ipv4: fallback_v4.map(|ip| ip.to_string()),
                local_ipv6: fallback_v6.map(|ip| ip.to_string()),
                dns_servers: primary_dns,
                is_primary: true,
            },
        );
    } else if !interfaces.is_empty() {
        let fallback_v4_str = fallback_v4.map(|ip| ip.to_string());
        let fallback_v6_str = fallback_v6.map(|ip| ip.to_string());
        let best_pos = interfaces
            .iter()
            .position(|iface| {
                (fallback_v4_str.is_some() && iface.lan_ipv4 == fallback_v4_str)
                    || (fallback_v6_str.is_some() && iface.local_ipv6 == fallback_v6_str)
            })
            .unwrap_or(0);
        let mut primary = interfaces.remove(best_pos);
        primary.is_primary = true;
        if primary.wifi_ssid.is_none() {
            primary.wifi_ssid.clone_from(&wifi_ssid);
        }
        if primary.dns_servers.is_empty() {
            #[cfg(target_os = "macos")]
            {
                let servers = parse_scutil_dns_nameservers(&scutil_raw, Some(&primary.name));
                primary.dns_servers = if servers.is_empty() {
                    resolv_dns
                } else {
                    servers
                };
            }
            #[cfg(not(target_os = "macos"))]
            {
                primary.dns_servers = resolv_dns;
            }
        }
        interfaces.insert(0, primary);
    } else {
        #[cfg(target_os = "macos")]
        let default_dns = {
            let servers = parse_scutil_dns_nameservers(&scutil_raw, None);
            if servers.is_empty() {
                resolv_dns
            } else {
                servers
            }
        };
        #[cfg(not(target_os = "macos"))]
        let default_dns = resolv_dns;

        let name = fallback_service.clone().unwrap_or_default();
        if !name.is_empty()
            || wifi_ssid.is_some()
            || fallback_v4.is_some()
            || fallback_v6.is_some()
            || !default_dns.is_empty()
        {
            interfaces.push(LocalNetworkInterface {
                name,
                wifi_ssid: wifi_ssid.clone(),
                lan_ipv4: fallback_v4.map(|ip| ip.to_string()),
                local_ipv6: fallback_v6.map(|ip| ip.to_string()),
                dns_servers: default_dns,
                is_primary: true,
            });
        }
    }

    let primary = interfaces.first();
    let interface_name = primary
        .map(|iface| iface.name.clone())
        .filter(|name| !name.is_empty())
        .or(primary_interface)
        .or(fallback_service);
    let top_wifi_ssid = primary
        .and_then(|iface| iface.wifi_ssid.clone())
        .or(wifi_ssid);
    let lan_ipv4 = primary
        .and_then(|iface| iface.lan_ipv4.clone())
        .or_else(|| fallback_v4.map(|ip| ip.to_string()));
    let local_ipv6 = primary
        .and_then(|iface| iface.local_ipv6.clone())
        .or_else(|| fallback_v6.map(|ip| ip.to_string()));
    let dns_servers = primary
        .map(|iface| iface.dns_servers.clone())
        .unwrap_or_default();

    LocalNetworkSnapshot {
        interface_name,
        wifi_ssid: top_wifi_ssid,
        lan_ipv4,
        local_ipv6,
        dns_servers,
        interfaces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ProxyEndpoint;

    #[test]
    fn parses_cloudflare_trace_lines() {
        let sample = "fl=21f12\nh=1.1.1.1\nip=1.91.98.10\nts=1710000000\ncolo=SIN\nloc=sg\n";
        let trace = parse_cloudflare_trace(sample);
        assert_eq!(trace.ip.as_deref(), Some("1.91.98.10"));
        assert_eq!(trace.loc.as_deref(), Some("SG"));
        assert_eq!(trace.colo.as_deref(), Some("SIN"));
    }

    #[test]
    fn parses_ipinfo_and_ipwho_json_payloads() {
        let ipinfo = r#"{
            "ip": "191.9.81.0",
            "city": "Shenyang",
            "country": "CN",
            "org": "AS4134 China Telecom"
        }"#;
        let parsed = parse_ipinfo_json(ipinfo).unwrap();
        assert_eq!(parsed.ip, "191.9.81.0");
        assert_eq!(parsed.city.as_deref(), Some("Shenyang"));
        assert_eq!(parsed.country_code.as_deref(), Some("CN"));
        assert_eq!(parsed.asn.as_deref(), Some("AS4134"));
        assert_eq!(parsed.isp.as_deref(), Some("China Telecom"));

        let ipwho = r#"{
            "success": true,
            "ip": "1.91.98.10",
            "country": "Singapore",
            "country_code": "SG",
            "city": "Singapore",
            "connection": { "asn": 114514, "isp": "Cloud Network Ltd." }
        }"#;
        let parsed_who = parse_ipwho_json(ipwho).unwrap();
        assert_eq!(parsed_who.ip, "1.91.98.10");
        assert_eq!(parsed_who.country.as_deref(), Some("Singapore"));
        assert_eq!(parsed_who.country_code.as_deref(), Some("SG"));
        assert_eq!(parsed_who.asn.as_deref(), Some("AS114514"));
        assert_eq!(parsed_who.isp.as_deref(), Some("Cloud Network Ltd."));

        assert!(parse_ipwho_json(r#"{"success":false,"message":"rate limit"}"#).is_err());
    }

    #[test]
    fn parses_ipify_and_resolves_local_proxy_url() {
        assert_eq!(
            parse_ipify_body(r#"{"ip":"203.0.113.5"}"#).as_deref(),
            Some("203.0.113.5")
        );
        assert_eq!(
            parse_ipify_body("2406:da18:88a:3304::1").as_deref(),
            Some("2406:da18:88a:3304::1")
        );
        assert_eq!(parse_ipify_body("not-an-ip"), None);

        let runtime = RuntimeSettings {
            system_proxy_services: vec![],
            system_proxy_endpoint: ProxyEndpoint {
                host: "0.0.0.0".into(),
                port: 7890,
            },
            system_proxy_socks_endpoint: None,
            system_proxy_unified: true,
        };
        assert_eq!(
            resolve_local_proxy_url(Some(&runtime)).as_deref(),
            Some("http://127.0.0.1:7890")
        );

        let zero_port = RuntimeSettings {
            system_proxy_endpoint: ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 0,
            },
            ..runtime
        };
        assert_eq!(resolve_local_proxy_url(Some(&zero_port)), None);

        let socks_only = RuntimeSettings {
            system_proxy_services: vec![],
            system_proxy_endpoint: ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 0,
            },
            system_proxy_socks_endpoint: Some(ProxyEndpoint {
                host: "0.0.0.0".into(),
                port: 7891,
            }),
            system_proxy_unified: false,
        };
        assert_eq!(
            resolve_local_proxy_url(Some(&socks_only)).as_deref(),
            Some("socks5h://127.0.0.1:7891")
        );
        assert!(
            build_proxy_client("socks5h://127.0.0.1:7891", PROBE_TIMEOUT).is_ok(),
            "reqwest socks feature must support socks5h:// proxy clients"
        );

        let socks_ipv6 = RuntimeSettings {
            system_proxy_socks_endpoint: Some(ProxyEndpoint {
                host: "::1".into(),
                port: 1080,
            }),
            ..socks_only
        };
        assert_eq!(
            resolve_local_proxy_url(Some(&socks_ipv6)).as_deref(),
            Some("socks5h://[::1]:1080")
        );
    }

    #[test]
    fn bounds_response_body_to_64kib_and_enforces_deadline() {
        let oversized = vec![b'a'; MAX_RESPONSE_BODY_BYTES * 2];
        let text = read_bounded_text_from_reader(
            oversized.as_slice(),
            MAX_RESPONSE_BODY_BYTES,
            Instant::now() + PROBE_TIMEOUT,
        )
        .unwrap();
        assert_eq!(text.len(), MAX_RESPONSE_BODY_BYTES);

        let expired = Instant::now();
        let err =
            read_bounded_text_from_reader(oversized.as_slice(), MAX_RESPONSE_BODY_BYTES, expired)
                .unwrap_err();
        assert_eq!(err, ERROR_TIMEOUT);
    }

    #[test]
    fn http_latency_probe_discards_body_and_handles_head_405_fallback() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for step in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                if step == 0 {
                    let _ = stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 1048576\r\nConnection: close\r\n\r\n",
                    );
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
        });

        let client = build_direct_client(Duration::from_secs(2)).unwrap();
        let (code, rtt) = probe_http_latency_with_timeout(
            &client,
            &format!("http://{addr}/health"),
            Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(code, 200);
        assert!(rtt >= 1);
        server.join().unwrap();
    }

    #[test]
    fn site_and_route_probes_route_through_verge_proxy_and_fail_clearly_when_offline() {
        use std::io::Write;
        use std::net::TcpListener;

        let direct_rules = vec![RuleEntry {
            kind: "DOMAIN-SUFFIX".into(),
            payload: "example.com".into(),
            proxy: "DIRECT".into(),
            size: -1,
        }];
        let site = NetworkTestSite {
            id: "direct-site".into(),
            name: "Example".into(),
            url: "http://example.com/ping".into(),
            custom: true,
        };
        let proxies = ProxySnapshot::default();

        let offline_site = probe_site(
            &site,
            None,
            false,
            &direct_rules,
            &proxies,
            Some(RunMode::Rule),
        );
        assert!(!offline_site.ok);
        assert_eq!(offline_site.error.as_deref(), Some(ERROR_PROXY_UNAVAILABLE));

        let offline_route = probe_route(
            "example.com",
            None,
            false,
            &direct_rules,
            &proxies,
            Some(RunMode::Rule),
        );
        assert_eq!(
            offline_route.error.as_deref(),
            Some(ERROR_PROXY_UNAVAILABLE)
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let read = stream.read(&mut buf).unwrap_or(0);
            let request_line = String::from_utf8_lossy(&buf[..read]).into_owned();
            let _ = stream.write_all(
                b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            request_line
        });

        let proxy_url = format!("http://{proxy_addr}");
        let sample = probe_site(
            &site,
            Some(&proxy_url),
            true,
            &direct_rules,
            &proxies,
            Some(RunMode::Rule),
        );
        let captured = server.join().unwrap();
        assert!(sample.ok);
        assert!(
            captured.starts_with("HEAD http://example.com/ping "),
            "even DIRECT-classified sites must route through Verge proxy; got: {captured}"
        );
    }

    #[test]
    fn normalizes_route_probe_targets() {
        assert_eq!(
            normalize_probe_url("api.github.com").unwrap(),
            "https://api.github.com"
        );
        assert_eq!(
            normalize_probe_url("http://example.com/health").unwrap(),
            "http://example.com/health"
        );
        assert_eq!(
            normalize_probe_url("2001:db8::1").unwrap(),
            "https://[2001:db8::1]"
        );
        assert!(normalize_probe_url("").is_err());
        assert!(normalize_probe_url("bad host").is_err());
    }

    #[test]
    fn parses_ipsb_and_ipapico_json_payloads() {
        let ipsb = r#"{
            "ip": "1.1.1.1",
            "country": "Australia",
            "country_code": "au",
            "city": "Sydney",
            "asn": 13335,
            "organization": "Cloudflare, Inc."
        }"#;
        let parsed_sb = parse_ipsb_json(ipsb).unwrap();
        assert_eq!(parsed_sb.ip, "1.1.1.1");
        assert_eq!(parsed_sb.country.as_deref(), Some("Australia"));
        assert_eq!(parsed_sb.country_code.as_deref(), Some("AU"));
        assert_eq!(parsed_sb.city.as_deref(), Some("Sydney"));
        assert_eq!(parsed_sb.asn.as_deref(), Some("AS13335"));
        assert_eq!(parsed_sb.isp.as_deref(), Some("Cloudflare, Inc."));

        let ipapico = r#"{
            "ip": "8.8.8.8",
            "city": "Mountain View",
            "country_code": "US",
            "country_name": "United States",
            "asn": "AS15169",
            "org": "Google LLC"
        }"#;
        let parsed_co = parse_ipapico_json(ipapico).unwrap();
        assert_eq!(parsed_co.ip, "8.8.8.8");
        assert_eq!(parsed_co.country.as_deref(), Some("United States"));
        assert_eq!(parsed_co.country_code.as_deref(), Some("US"));
        assert_eq!(parsed_co.city.as_deref(), Some("Mountain View"));
        assert_eq!(parsed_co.asn.as_deref(), Some("AS15169"));
        assert_eq!(parsed_co.isp.as_deref(), Some("Google LLC"));

        assert!(
            parse_ipapico_json(r#"{"error":true,"reason":"RateLimited","message":"Too many"}"#)
                .is_err()
        );
    }

    #[test]
    fn shared_provider_fields_preserve_display_and_observation_contracts() {
        let body = r#"{"ip":"203.0.113.9","country":"jp","region":"Tokyo","org":"AS64512 Example","hosting":true}"#;
        let display = parse_ipapico_json(body).unwrap();
        let observation = parse_ipapico_observation(body, 123).unwrap();
        assert_eq!(display.country_code.as_deref(), Some("JP"));
        assert_eq!(display.country_code, observation.country_code);
        assert_eq!(display.asn, observation.asn);
        assert_eq!(display.isp, observation.org);
        assert_eq!(display.city, observation.region);
        assert_eq!(observation.city, None);
        assert_eq!(observation.ip_type.as_deref(), Some("hosting"));
        assert_eq!(observation.probed_at, 123);
        let invalid_ip = r#"{"ip":"unknown","org":"示例网络"}"#;
        assert_eq!(
            parse_ipinfo_json(invalid_ip).unwrap().isp.as_deref(),
            Some("示例网络")
        );
        assert!(parse_ipinfo_observation(invalid_ip, 123).is_err());
    }

    #[test]
    fn probes_custom_plaintext_and_json_providers_over_local_http() {
        use crate::domain::{CustomIpFieldMapping, CustomIpProviderConfig, CustomIpResponseFormat};
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let read = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..read]);
                let (content_type, body) = if req.contains("GET /json") {
                    (
                        "application/json",
                        r#"{"data":{"ip":"203.0.113.88","cc":"SG","city":"Singapore","asn":13335,"org":"Cloudflare"}}"#,
                    )
                } else {
                    ("text/plain", "198.51.100.24\n")
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let plain_settings = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: "Local Plain".into(),
                ipv4_url: format!("http://{addr}/plain"),
                ipv6_url: String::new(),
                format: CustomIpResponseFormat::PlainText,
                mapping: CustomIpFieldMapping::default(),
            },
        };
        let plain_pair = probe_direct_outbound_with_provider(&plain_settings);
        assert_eq!(plain_pair.error, None);
        assert_eq!(plain_pair.ipv4.as_ref().unwrap().ip, "198.51.100.24");
        assert!(plain_pair.ipv4.as_ref().unwrap().latency_ms.is_some());

        let json_settings = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: "Local JSON".into(),
                ipv4_url: format!("http://{addr}/json"),
                ipv6_url: String::new(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "data.ip".into(),
                    country_path: "data.cc".into(),
                    region_path: String::new(),
                    city_path: "data.city".into(),
                    org_path: "data.org".into(),
                    asn_path: "data.asn".into(),
                    ip_type_path: None,
                },
            },
        };
        let json_pair = probe_direct_outbound_with_provider(&json_settings);
        assert_eq!(json_pair.error, None);
        let info = json_pair.ipv4.as_ref().unwrap();
        assert_eq!(info.ip, "203.0.113.88");
        assert_eq!(info.country_code.as_deref(), Some("SG"));
        assert_eq!(info.city.as_deref(), Some("Singapore"));
        assert_eq!(info.asn.as_deref(), Some("AS13335"));
        assert_eq!(info.isp.as_deref(), Some("Cloudflare"));

        server.join().unwrap();

        let invalid = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig::default(),
        };
        let invalid_pair = probe_direct_outbound_with_provider(&invalid);
        assert!(invalid_pair.ipv4.is_none());
        assert!(invalid_pair.error.is_some());
    }

    #[test]
    fn parses_resolv_conf_nameservers_deduplicated_and_capped() {
        let sample = r#"
# macOS Notice
; semicolon comment
search example.local
options ndots:2
nameserver 192.168.1.1
nameserver 1.1.1.1 # inline comment
nameserver 192.168.1.1
nameserver not-an-ip
nameserver 2606:4700:4700::1111
nameserver 8.8.8.8
"#;
        assert_eq!(
            parse_resolv_conf_nameservers(sample),
            vec![
                "192.168.1.1".to_owned(),
                "1.1.1.1".to_owned(),
                "2606:4700:4700::1111".to_owned(),
            ]
        );
        assert_eq!(
            parse_resolv_conf_nameservers("nameserver fe80::1%en0\n"),
            vec!["fe80::1%en0".to_owned()]
        );
        assert!(parse_resolv_conf_nameservers("# empty\nsearch lan\n").is_empty());
    }

    #[test]
    fn filters_usable_local_ipv4_and_ipv6_addresses() {
        assert!(is_usable_local_ipv4(Ipv4Addr::new(192, 168, 1, 24)));
        assert!(is_usable_local_ipv4(Ipv4Addr::new(10, 0, 0, 5)));
        assert!(is_usable_local_ipv4(Ipv4Addr::new(172, 16, 4, 9)));
        assert!(is_usable_local_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_usable_local_ipv4(Ipv4Addr::LOCALHOST));
        assert!(!is_usable_local_ipv4(Ipv4Addr::UNSPECIFIED));
        assert!(!is_usable_local_ipv4(Ipv4Addr::new(169, 254, 1, 2)));
        assert!(!is_usable_local_ipv4(Ipv4Addr::new(224, 0, 0, 1)));
        assert!(!is_usable_local_ipv4(Ipv4Addr::BROADCAST));
        assert!(!is_usable_local_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(!is_usable_local_ipv4(Ipv4Addr::new(198, 19, 255, 254)));

        assert!(is_usable_local_ipv6(
            "2406:da18:88a:3304::1".parse::<Ipv6Addr>().unwrap()
        ));
        assert!(is_usable_local_ipv6("fd00::1".parse::<Ipv6Addr>().unwrap()));
        assert!(!is_usable_local_ipv6(Ipv6Addr::LOCALHOST));
        assert!(!is_usable_local_ipv6(Ipv6Addr::UNSPECIFIED));
        assert!(!is_usable_local_ipv6(
            "fe80::1".parse::<Ipv6Addr>().unwrap()
        ));
        assert!(!is_usable_local_ipv6(
            "febf::1".parse::<Ipv6Addr>().unwrap()
        ));
        assert!(!is_usable_local_ipv6(
            "ff02::1".parse::<Ipv6Addr>().unwrap()
        ));
        assert!(!is_usable_local_ipv6(
            "::ffff:192.168.1.1".parse::<Ipv6Addr>().unwrap()
        ));
    }

    #[test]
    fn collect_local_network_info_returns_valid_filtered_fields() {
        let snapshot = collect_local_network_info();
        assert!(snapshot.dns_servers.len() <= MAX_LOCAL_DNS_SERVERS);
        if let Some(ip) = snapshot.lan_ipv4.as_deref() {
            let parsed = ip.parse::<Ipv4Addr>().expect("lan_ipv4 must parse as IPv4");
            assert!(is_usable_local_ipv4(parsed));
        }
        if let Some(ip) = snapshot.local_ipv6.as_deref() {
            let parsed = ip
                .parse::<Ipv6Addr>()
                .expect("local_ipv6 must parse as IPv6");
            assert!(is_usable_local_ipv6(parsed));
        }
    }

    #[test]
    fn parses_ifconfig_output_for_physical_ipv4_and_global_ipv6() {
        let sample = r#"
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	ether 9e:eb:24:80:6d:71
	inet6 fe80::e1:1c67:697b:dda8%en0 prefixlen 64 secured scopeid 0xe
	inet6 240e:390:2cb:6890::old prefixlen 64 deprecated autoconf
	inet6 240e:390:2cb:6890:cf3:6e4b:9b13:3c94%en0 prefixlen 64 autoconf secured
	inet 198.18.0.1 netmask 0xffff0000
	inet 192.168.1.118 netmask 0xffffff00 broadcast 192.168.1.255
	status: active
"#;
        let (v4, v6) = parse_ifconfig_interface_ips(sample);
        assert_eq!(v4, Some(Ipv4Addr::new(192, 168, 1, 118)));
        assert_eq!(
            v6,
            Some(
                "240e:390:2cb:6890:cf3:6e4b:9b13:3c94"
                    .parse::<Ipv6Addr>()
                    .unwrap()
            )
        );

        let link_local_only =
            "\tinet6 fe80::1%en0 prefixlen 64\n\tinet 127.0.0.1 netmask 0xff000000\n";
        assert_eq!(parse_ifconfig_interface_ips(link_local_only), (None, None));
    }

    #[test]
    fn parses_scutil_dns_preferring_scoped_primary_interface_and_deduplicating() {
        let sample = r#"
DNS configuration

resolver #1
  nameserver[0] : 198.18.0.2
  if_index : 20 (utun4)
  flags    : Request A records

resolver #2
  domain   : corp.internal
  nameserver[0] : 10.20.0.53
  if_index : 14 (en0)

DNS configuration (for scoped queries)

resolver #1
  search domain[0] : lan
  nameserver[0] : 192.168.1.1
  nameserver[1] : 1.1.1.1
  nameserver[2] : 192.168.1.1
  nameserver[3] : 2606:4700:4700::1111
  nameserver[4] : 8.8.8.8
  if_index : 14 (en0)
  flags    : Scoped, Request A records
"#;
        // When primary interface is en0, prefers the scoped en0 resolver over TUN's resolver #1.
        assert_eq!(
            parse_scutil_dns_nameservers(sample, Some("en0")),
            vec![
                "192.168.1.1".to_owned(),
                "1.1.1.1".to_owned(),
                "2606:4700:4700::1111".to_owned(),
            ]
        );
        // Without a matching interface, falls back to the main default resolver #1.
        assert_eq!(
            parse_scutil_dns_nameservers(sample, Some("en5")),
            vec!["198.18.0.2".to_owned()]
        );
        assert_eq!(
            parse_scutil_dns_nameservers(sample, None),
            vec!["198.18.0.2".to_owned()]
        );
        assert!(
            parse_scutil_dns_nameservers("No DNS configuration available\n", Some("en0"))
                .is_empty()
        );
        assert_eq!(
            parse_scutil_dns_for_interface(sample, "en0"),
            vec![
                "192.168.1.1".to_owned(),
                "1.1.1.1".to_owned(),
                "2606:4700:4700::1111".to_owned(),
            ]
        );
        assert!(parse_scutil_dns_for_interface(sample, "en5").is_empty());
    }

    #[test]
    fn parses_multi_interface_ifconfig_and_linux_ip_addr_outputs() {
        let mac_sample = r#"
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
	inet 127.0.0.1 netmask 0xff000000
en6: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet 192.168.99.10 netmask 0xffffff00
	status: inactive
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet 192.168.1.24 netmask 0xffffff00 broadcast 192.168.1.255
	inet6 fe80::1%en0 prefixlen 64
	inet6 240e:390::1 prefixlen 64 autoconf secured
	status: active
en1: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet 192.168.1.92 netmask 0xffffff00 broadcast 192.168.1.255
	status: active
awdl0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet6 fe80::40e4:5aff:fe40:f4d3%awdl0 prefixlen 64
	status: active
utun4: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1380
	inet 100.64.0.12 --> 100.64.0.12 netmask 0xffffffff
utun5: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1500
	inet 198.18.0.1 --> 198.18.0.1 netmask 0xffff0000
"#;
        let parsed = parse_ifconfig_all_interfaces(mac_sample);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, "en0");
        assert_eq!(parsed[0].1, Some(Ipv4Addr::new(192, 168, 1, 24)));
        assert_eq!(
            parsed[0].2,
            Some("240e:390::1".parse::<Ipv6Addr>().unwrap())
        );
        assert_eq!(parsed[1].0, "en1");
        assert_eq!(parsed[1].1, Some(Ipv4Addr::new(192, 168, 1, 92)));
        assert_eq!(parsed[1].2, None);
        assert_eq!(parsed[2].0, "utun4");
        assert_eq!(parsed[2].1, Some(Ipv4Addr::new(100, 64, 0, 12)));

        let linux_sample = r#"
1: lo    inet 127.0.0.1/8 scope host lo
2: eth0    inet 192.168.10.5/24 brd 192.168.10.255 scope global dynamic eth0
2: eth0    inet6 2001:db8::5/64 scope global dynamic
3: wlan0    inet 10.0.0.8/24 brd 10.0.0.255 scope global wlan0
4: tun0    inet 198.18.0.1/16 scope global tun0
"#;
        let linux_parsed = parse_linux_ip_addr_output(linux_sample);
        assert_eq!(linux_parsed.len(), 2);
        assert_eq!(linux_parsed[0].0, "eth0");
        assert_eq!(linux_parsed[0].1, Some(Ipv4Addr::new(192, 168, 10, 5)));
        assert_eq!(
            linux_parsed[0].2,
            Some("2001:db8::5".parse::<Ipv6Addr>().unwrap())
        );
        assert_eq!(linux_parsed[1].0, "wlan0");
        assert_eq!(linux_parsed[1].1, Some(Ipv4Addr::new(10, 0, 0, 8)));

        let snapshot = LocalNetworkSnapshot {
            interface_name: Some("en0".into()),
            lan_ipv4: Some("192.168.1.24".into()),
            interfaces: vec![
                LocalNetworkInterface {
                    name: "en0".into(),
                    wifi_ssid: Some("Office-5G".into()),
                    lan_ipv4: Some("192.168.1.24".into()),
                    local_ipv6: None,
                    dns_servers: vec!["192.168.1.1".into()],
                    is_primary: true,
                },
                LocalNetworkInterface {
                    name: "en1".into(),
                    wifi_ssid: None,
                    lan_ipv4: Some("192.168.1.92".into()),
                    local_ipv6: None,
                    dns_servers: vec!["1.1.1.1".into()],
                    is_primary: false,
                },
            ],
            ..LocalNetworkSnapshot::default()
        };
        assert_eq!(snapshot.resolve_interface(None).unwrap().name, "en0");
        assert_eq!(snapshot.resolve_interface(Some("en1")).unwrap().name, "en1");
        assert_eq!(
            snapshot.resolve_interface(Some("missing")).unwrap().name,
            "en0"
        );
    }

    #[test]
    fn multi_source_probes_include_four_canonical_sources_and_support_single_source_offline() {
        let rules = vec![RuleEntry {
            kind: "DOMAIN-SUFFIX".into(),
            payload: "ip.sb".into(),
            proxy: "DIRECT".into(),
            size: -1,
        }];
        let proxies = ProxySnapshot::default();
        let all = probe_multi_source(None, false, &rules, &proxies, Some(RunMode::Rule));
        assert_eq!(all.len(), 4);
        assert_eq!(
            all.iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            MULTI_SOURCE_NAMES.to_vec()
        );
        assert_eq!(all[2].name, "ip.sb");
        assert_eq!(all[2].route_tag, "DIRECT");
        assert_eq!(all[2].error.as_deref(), Some(ERROR_PROXY_UNAVAILABLE));

        let single =
            probe_single_multi_source("ip.sb", None, false, &rules, &proxies, Some(RunMode::Rule));
        assert_eq!(single.name, "ip.sb");
        assert_eq!(single.route_tag, "DIRECT");
        assert_eq!(single.error.as_deref(), Some(ERROR_PROXY_UNAVAILABLE));
    }

    #[test]
    fn extracts_ip_type_from_custom_path_and_known_provider_fields_without_guessing() {
        // Explicit custom `ip_type_path` extracts nested labels and normalizes canonical spelling.
        let custom_root = serde_json::json!({
            "data": {
                "network": { "ip_type": "Residential" },
                "alt": [{ "category": "Data Center" }]
            }
        });
        assert_eq!(
            extract_ip_type_from_json(&custom_root, Some("data.network.ip_type")).as_deref(),
            Some("residential")
        );
        assert_eq!(
            extract_ip_type_from_json(&custom_root, Some("data.alt.0.category")).as_deref(),
            Some("datacenter")
        );
        // When explicit `ip_type_path` points to a missing field, do not fabricate a guess.
        assert_eq!(
            extract_ip_type_from_json(&custom_root, Some("data.missing")),
            None
        );

        // Known provider structured JSON fields.
        let ipinfo_isp = serde_json::json!({
            "ip": "104.28.41.91",
            "company": { "name": "Comcast", "type": "ISP" }
        });
        assert_eq!(
            extract_ip_type_from_json(&ipinfo_isp, None).as_deref(),
            Some("isp")
        );

        let ipinfo_asn_hosting = serde_json::json!({
            "ip": "203.0.113.5",
            "asn": { "asn": "AS14061", "type": "hosting" }
        });
        assert_eq!(
            extract_ip_type_from_json(&ipinfo_asn_hosting, None).as_deref(),
            Some("hosting")
        );

        let privacy_hosting = serde_json::json!({
            "ip": "198.51.100.7",
            "privacy": { "hosting": true, "vpn": false }
        });
        assert_eq!(
            extract_ip_type_from_json(&privacy_hosting, None).as_deref(),
            Some("hosting")
        );

        let mobile_flag = serde_json::json!({
            "ip": "198.51.100.8",
            "mobile": true
        });
        assert_eq!(
            extract_ip_type_from_json(&mobile_flag, None).as_deref(),
            Some("mobile")
        );

        // ipwho.is uses top-level `"type": "IPv4"` — must NEVER be misread as `ip_type`.
        let ipwho_plain = serde_json::json!({
            "success": true,
            "ip": "203.0.113.9",
            "type": "IPv4",
            "connection": { "asn": 13335, "isp": "Cloudflare" }
        });
        assert_eq!(extract_ip_type_from_json(&ipwho_plain, None), None);

        // Standard free ipinfo JSON without type fields must return None (never guess from org).
        let free_ipinfo = serde_json::json!({
            "ip": "8.8.8.8",
            "city": "Mountain View",
            "region": "California",
            "country": "US",
            "org": "AS15169 Google LLC"
        });
        assert_eq!(extract_ip_type_from_json(&free_ipinfo, None), None);
    }

    #[test]
    fn parse_custom_observation_populates_region_city_asn_org_and_ip_type() {
        let body = r#"{
            "data": {
                "ip": "104.28.41.91",
                "cc": "us",
                "region": "California",
                "city": "San Jose",
                "asn": 7922,
                "org": "Comcast Cable Communications",
                "network": { "kind": "Residential" }
            }
        }"#;
        let mapping = CustomIpFieldMapping {
            ip_path: "data.ip".into(),
            country_path: "data.cc".into(),
            region_path: "data.region".into(),
            city_path: "data.city".into(),
            org_path: "data.org".into(),
            asn_path: "data.asn".into(),
            ip_type_path: Some("data.network.kind".into()),
        };

        let obs = parse_custom_observation(
            body,
            CustomIpResponseFormat::Json,
            &mapping,
            "custom",
            1_766_904_000,
        )
        .unwrap();
        assert_eq!(obs.ip, "104.28.41.91");
        assert_eq!(obs.country, None);
        assert_eq!(obs.country_code.as_deref(), Some("US"));
        assert_eq!(obs.region.as_deref(), Some("California"));
        assert_eq!(obs.city.as_deref(), Some("San Jose"));
        assert_eq!(obs.asn.as_deref(), Some("AS7922"));
        assert_eq!(obs.org.as_deref(), Some("Comcast Cable Communications"));
        assert_eq!(obs.ip_type.as_deref(), Some("residential"));
        assert_eq!(obs.probed_at, 1_766_904_000);
        assert_eq!(obs.provider_id, "custom");

        // Built-in ipinfo observation extracts region, split ASN/org, and company.type.
        let ipinfo_obs = parse_ipinfo_observation(
            r#"{"ip":"203.0.113.4","country":"JP","region":"Tokyo","city":"Shibuya","org":"AS2497 Internet Initiative Japan","company":{"type":"isp"}}"#,
            1_766_904_001,
        )
        .unwrap();
        assert_eq!(ipinfo_obs.region.as_deref(), Some("Tokyo"));
        assert_eq!(ipinfo_obs.city.as_deref(), Some("Shibuya"));
        assert_eq!(ipinfo_obs.asn.as_deref(), Some("AS2497"));
        assert_eq!(ipinfo_obs.org.as_deref(), Some("Internet Initiative Japan"));
        assert_eq!(ipinfo_obs.ip_type.as_deref(), Some("isp"));
    }

    #[test]
    fn redacts_proxy_credentials_from_error_messages() {
        let proxy_url = "http://alice_ops:s3cr3t!pass@127.0.0.1:1080";
        let raw_error = format!(
            "error sending request via {proxy_url}: proxy auth failed for alice_ops (s3cr3t!pass)"
        );
        let redacted = redact_proxy_error_message(&raw_error, proxy_url);
        assert!(!redacted.contains("alice_ops"));
        assert!(!redacted.contains("s3cr3t!pass"));
        assert!(redacted.contains("127.0.0.1:1080"));
        assert!(redacted.contains("[REDACTED]"));

        // Percent-encoded credentials must be scrubbed in both raw and decoded forms.
        let encoded_proxy = "socks5h://user%40corp:p%3Assword99@127.0.0.1:1081";
        let encoded_err = "proxy socks5h://user%40corp:p%3Assword99@127.0.0.1:1081 rejected user@corp / p:ssword99";
        let redacted_encoded = redact_proxy_error_message(encoded_err, encoded_proxy);
        for leaked in ["user%40corp", "user@corp", "p%3Assword99", "p:ssword99"] {
            assert!(
                !redacted_encoded.contains(leaked),
                "redacted error leaked `{leaked}`: {redacted_encoded}"
            );
        }

        // Credential-free URLs preserve normal error messages intact.
        assert_eq!(
            redact_proxy_error_message("Connection failed", "http://127.0.0.1:1080"),
            "Connection failed"
        );
    }

    #[test]
    fn probe_exit_ip_via_proxy_rejects_invalid_inputs_without_leaking_credentials() {
        let settings = IpProviderSettings::default();

        for bad_proxy in [
            "ftp://alice_secret:pass_secret@127.0.0.1:1080",
            "not a valid url http://alice_secret:pass_secret@bad",
            "",
        ] {
            let err =
                probe_exit_ip_via_proxy(bad_proxy, &settings, Duration::from_secs(5)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert!(!err.message.contains("alice_secret"));
            assert!(!err.message.contains("pass_secret"));
        }

        let zero_timeout =
            probe_exit_ip_via_proxy("http://127.0.0.1:1080", &settings, Duration::ZERO)
                .unwrap_err();
        assert_eq!(zero_timeout.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn auto_probe_stops_after_four_failed_requests() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut count = 0;
            for connection in listener.incoming() {
                let mut stream = connection.unwrap();
                let mut buf = [0; 2048];
                if stream.read(&mut buf).unwrap() == 0 {
                    return count;
                }
                count += 1;
                stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
            count
        });
        let result = probe_exit_ip_via_proxy(
            &format!("http://{addr}"),
            &IpProviderSettings::default(),
            Duration::from_secs(5),
        )
        .unwrap();
        drop(std::net::TcpStream::connect(addr).unwrap());
        // Auto mode tries 3 IPv4 fallback providers (ipinfo, ipwho, cloudflare) + 1 IPv6 provider (ipify).
        assert_eq!(server.join().unwrap(), 4);
        assert!(result.ipv4.is_none() && result.ipv6.is_none());
    }

    #[test]
    fn probe_exit_ip_via_proxy_uses_explicit_proxy_only_and_redacts_failure_errors() {
        use crate::domain::CustomIpProviderConfig;
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let read = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..read]);
            assert!(
                req.contains("GET http://probe.invalid/v4 HTTP/1.1"),
                "request did not route through explicit HTTP proxy: {req}"
            );
            assert!(
                req.to_ascii_lowercase().contains("proxy-authorization:"),
                "explicit proxy credentials were not sent: {req}"
            );
            let body = r#"{"data":{"ip":"104.28.41.91","cc":"US","region":"California","city":"San Jose","asn":7922,"org":"Comcast","type":"residential"}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });

        let settings = IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: "Local Proxy Probe".into(),
                ipv4_url: "http://probe.invalid/v4".into(),
                ipv6_url: String::new(),
                format: CustomIpResponseFormat::Json,
                mapping: CustomIpFieldMapping {
                    ip_path: "data.ip".into(),
                    country_path: "data.cc".into(),
                    region_path: "data.region".into(),
                    city_path: "data.city".into(),
                    org_path: "data.org".into(),
                    asn_path: "data.asn".into(),
                    ip_type_path: Some("data.type".into()),
                },
            },
        };

        let result = probe_exit_ip_via_proxy(
            &format!("http://proxy_user:proxy_pass@{proxy_addr}"),
            &settings,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(result.provider_id, "custom");
        assert_eq!(result.ipv4_error, None);
        let obs = result
            .ipv4
            .expect("expected IPv4 observation via explicit proxy");
        assert_eq!(obs.ip, "104.28.41.91");
        assert_eq!(obs.country_code.as_deref(), Some("US"));
        assert_eq!(obs.region.as_deref(), Some("California"));
        assert_eq!(obs.city.as_deref(), Some("San Jose"));
        assert_eq!(obs.asn.as_deref(), Some("AS7922"));
        assert_eq!(obs.org.as_deref(), Some("Comcast"));
        assert_eq!(obs.ip_type.as_deref(), Some("residential"));
        server.join().unwrap();

        // Closed explicit proxy must fail cleanly without falling back to direct or leaking creds.
        let closed_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed_listener.local_addr().unwrap();
        drop(closed_listener);

        let failed = probe_exit_ip_via_proxy(
            &format!("http://proxy_user:proxy_pass@{closed_addr}"),
            &settings,
            Duration::from_secs(2),
        )
        .unwrap();
        assert!(failed.ipv4.is_none());
        let err_msg = failed
            .ipv4_error
            .expect("expected ipv4_error when explicit proxy is unreachable");
        assert!(!err_msg.contains("proxy_user"));
        assert!(!err_msg.contains("proxy_pass"));
    }

    #[test]
    fn unified_node_delay_reuses_the_proxy_connection_and_excludes_warmup() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for responses in [
                &[("HEAD", 204), ("HEAD", 204)][..],
                &[("HEAD", 405), ("GET", 204)],
                &[("HEAD", 502)],
                &[("HEAD", 204), ("HEAD", 504)],
                &[("HEAD", 204), ("HEAD", 0)],
                &[("HEAD", 204), ("HEAD", 1)],
            ] {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut conn = BufReader::new(stream);
                for (index, (method, status)) in responses.iter().enumerate() {
                    let mut line = String::new();
                    conn.read_line(&mut line).unwrap();
                    assert_eq!(
                        line,
                        format!("{method} http://probe.invalid/ping HTTP/1.1\r\n")
                    );
                    let mut auth = false;
                    loop {
                        line.clear();
                        assert_ne!(conn.read_line(&mut line).unwrap(), 0);
                        if line == "\r\n" {
                            break;
                        }
                        auth |= line
                            .to_ascii_lowercase()
                            .starts_with("proxy-authorization:");
                    }
                    assert!(auth);
                    if index == 0 && matches!(*status, 204 | 405) {
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    // Close without a response, or hold the socket until timeout.
                    if *status == 0 {
                        std::thread::sleep(Duration::from_millis(100));
                        break;
                    }
                    if *status == 1 {
                        let mut byte = [0];
                        let _ = conn.read(&mut byte);
                        break;
                    }
                    write!(
                        conn.get_mut(),
                        "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\n\r\n"
                    )
                    .unwrap();
                }
            }
        });
        let proxy = format!("http://user:pw@{addr}");
        let probe = || probe_node_delay_via_proxy(&proxy, "http://probe.invalid/ping", 5000, true);
        let started = Instant::now();
        let measured = probe().unwrap();
        assert!(started.elapsed().as_millis() >= u128::from(measured) + 60);
        let started = Instant::now();
        let get = probe().unwrap();
        assert!(started.elapsed().as_millis() >= u128::from(get) + 60);
        assert_eq!(probe().unwrap_err().code, ErrorCode::ProxyDelayFailed);
        assert_eq!(probe().unwrap_err().code, ErrorCode::RequestTimeout);
        let started = Instant::now();
        let first = probe().unwrap();
        assert!(started.elapsed().as_millis() >= u128::from(first) + 80);
        let timeout = probe_node_delay_via_proxy(&proxy, "http://probe.invalid/ping", 1000, true);
        assert_eq!(timeout.unwrap_err().code, ErrorCode::RequestTimeout);
        server.join().unwrap();
    }

    #[test]
    fn probe_delay_via_proxy_routes_through_explicit_proxy_handles_errors_and_redacts_creds() {
        use std::io::Write;
        use std::net::TcpListener;

        assert_eq!(
            probe_delay_via_proxy("http://127.0.0.1:8080", "ftp://example.com", 5_000)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            probe_delay_via_proxy("http://127.0.0.1:8080", "https://example.com", 0)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            probe_delay_via_proxy("http://127.0.0.1:8080", "https://example.com", 60_001)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for response in [
                "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 504 Gateway Timeout\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let read = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..read]);
                assert!(req.contains("GET http://probe.invalid/generate_204 HTTP/1.1"));
                assert!(req.to_ascii_lowercase().contains("proxy-authorization:"));
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });

        let proxy_url = format!("http://delay_user:delay_secret@{proxy_addr}");
        let delay =
            probe_delay_via_proxy(&proxy_url, "http://probe.invalid/generate_204", 5_000).unwrap();
        assert!(delay >= 1);

        let timeout_err =
            probe_delay_via_proxy(&proxy_url, "http://probe.invalid/generate_204", 5_000)
                .unwrap_err();
        assert_eq!(timeout_err.code, ErrorCode::RequestTimeout);

        let bad_gw_err =
            probe_delay_via_proxy(&proxy_url, "http://probe.invalid/generate_204", 5_000)
                .unwrap_err();
        assert_eq!(bad_gw_err.code, ErrorCode::ProxyDelayFailed);
        server.join().unwrap();

        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed.local_addr().unwrap();
        drop(closed);
        // Windows retries refused loopback SYN packets for ~2 s before surfacing
        // WSAECONNREFUSED, so give the connect attempt enough budget not to race
        // the OS error and misreport it as RequestTimeout.
        let err = probe_delay_via_proxy(
            &format!("http://delay_user:delay_secret@{closed_addr}"),
            "http://probe.invalid/generate_204",
            10_000,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ProxyDelayFailed);
        assert!(!err.message.contains("delay_user"));
        assert!(!err.message.contains("delay_secret"));
    }

    #[test]
    fn ipv6_budget_respects_both_deadlines() {
        let now = Instant::now();
        let short = now + Duration::from_millis(200);
        assert_eq!(ipv6_probe_deadline(short), short);
        let capped = ipv6_probe_deadline(now + Duration::from_secs(15));
        assert!(capped >= now + Duration::from_secs(3));
        assert!(capped <= Instant::now() + Duration::from_secs(3));
    }

    #[test]
    fn probe_auto_observations_falls_back_to_cloudflare_ipv4_when_ipinfo_and_ipwho_fail() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                workers.push(std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let read = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..read]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let response = match path {
                        "/ipinfo" => "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                        "/ipwho" => {
                            let body = r#"{"success":false,"message":"monthly limit exceeded"}"#;
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        "/trace" => {
                            let body = "fl=12f\nip=203.0.113.42\nloc=US\ncolo=SJC\n";
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        "/ipify6" => {
                            let body = r#"{"ip":"2001:db8::1"}"#;
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let ipinfo_url = format!("http://{addr}/ipinfo");
        let ipwho_url = format!("http://{addr}/ipwho");
        let trace_url = format!("http://{addr}/trace");
        let ipify6_url = format!("http://{addr}/ipify6");
        let endpoints = AutoProbeEndpoints {
            ipinfo_url: &ipinfo_url,
            ipwho_url: &ipwho_url,
            cloudflare_v4_url: &trace_url,
            ipify_v6_url: &ipify6_url,
        };
        let redactor = ProxyCredentialRedactor::from_proxy_url("", None);
        let result = probe_auto_observations_with_endpoints(
            &client,
            &endpoints,
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(2),
            1_700_000_000,
            &redactor,
        );
        server.join().unwrap();

        assert_eq!(result.provider_id, "auto");
        assert!(result.ipv4_error.is_none());
        let v4 = result.ipv4.expect("cloudflare IPv4 fallback must succeed");
        assert_eq!(v4.ip, "203.0.113.42");
        assert_eq!(v4.country_code.as_deref(), Some("US"));
        assert_eq!(v4.provider_id, "cloudflare");

        assert!(result.ipv6_error.is_none());
        let v6 = result.ipv6.expect("IPv6 probe must succeed");
        assert_eq!(v6.ip, "2001:db8::1");
    }

    #[test]
    fn probe_auto_observations_caps_stalled_provider_and_retains_ipv6_fallback() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex, mpsc};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let release_rx = Arc::clone(&release_rx);
                workers.push(std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let read = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..read]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let response = match path {
                        "/ipinfo" => {
                            let _ = release_rx
                                .lock()
                                .unwrap()
                                .recv_timeout(Duration::from_secs(5));
                            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_owned()
                        }
                        "/ipwho" => {
                            let body = r#"{"success":true,"ip":"2001:db8::99","country":"Japan","country_code":"JP","connection":{"asn":64512,"org":"Example ISP"}}"#;
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        "/trace" => {
                            let body = "fl=12f\nip=198.51.100.77\nloc=JP\ncolo=NRT\n";
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        "/ipify6" => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                        _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let ipinfo_url = format!("http://{addr}/ipinfo");
        let ipwho_url = format!("http://{addr}/ipwho");
        let trace_url = format!("http://{addr}/trace");
        let ipify6_url = format!("http://{addr}/ipify6");
        let endpoints = AutoProbeEndpoints {
            ipinfo_url: &ipinfo_url,
            ipwho_url: &ipwho_url,
            cloudflare_v4_url: &trace_url,
            ipify_v6_url: &ipify6_url,
        };
        let redactor = ProxyCredentialRedactor::from_proxy_url("", None);
        let result = probe_auto_observations_with_endpoints(
            &client,
            &endpoints,
            Instant::now() + Duration::from_secs(5),
            Duration::from_millis(200),
            1_700_000_000,
            &redactor,
        );
        let _ = release_tx.send(());
        server.join().unwrap();

        assert!(result.ipv4_error.is_none());
        let v4 = result
            .ipv4
            .expect("capped first provider must not starve IPv4 fallback");
        assert_eq!(v4.ip, "198.51.100.77");
        assert_eq!(v4.provider_id, "cloudflare");

        assert!(result.ipv6_error.is_none());
        let v6 = result
            .ipv6
            .expect("IPv6 from ipwho.is must be retained when api6.ipify.org fails");
        assert_eq!(v6.ip, "2001:db8::99");
        assert_eq!(v6.country_code.as_deref(), Some("JP"));
        assert_eq!(v6.asn.as_deref(), Some("AS64512"));
        assert_eq!(v6.provider_id, "ipwho");
    }

    #[test]
    fn probe_auto_observations_reserves_budget_for_cloudflare_under_short_timeout_with_production_cap()
     {
        use std::io::Write;
        use std::net::TcpListener;
        use std::sync::{Arc, Condvar, Mutex};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let server_release = Arc::clone(&release);
        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let release = Arc::clone(&server_release);
                workers.push(std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let read = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..read]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let response = match path {
                        "/ipinfo" | "/ipwho" => {
                            let (lock, cvar) = &*release;
                            let mut done = lock.lock().unwrap();
                            while !*done {
                                let (guard, timeout) = cvar
                                    .wait_timeout(done, Duration::from_secs(5))
                                    .unwrap();
                                done = guard;
                                if timeout.timed_out() {
                                    break;
                                }
                            }
                            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_owned()
                        }
                        "/trace" => {
                            let body = "fl=12f\nip=203.0.113.88\nloc=SG\ncolo=SIN\n";
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        }
                        "/ipify6" => "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                        _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });

        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let ipinfo_url = format!("http://{addr}/ipinfo");
        let ipwho_url = format!("http://{addr}/ipwho");
        let trace_url = format!("http://{addr}/trace");
        let ipify6_url = format!("http://{addr}/ipify6");
        let endpoints = AutoProbeEndpoints {
            ipinfo_url: &ipinfo_url,
            ipwho_url: &ipwho_url,
            cloudflare_v4_url: &trace_url,
            ipify_v6_url: &ipify6_url,
        };
        let redactor = ProxyCredentialRedactor::from_proxy_url("", None);
        // Use the exact production per-attempt cap (6s) with a short total budget (< 6s)
        // while BOTH ipinfo and ipwho stall completely: proportional budgeting must leave
        // positive time for the final Cloudflare IPv4 fallback to execute and succeed.
        let result = probe_auto_observations_with_endpoints(
            &client,
            &endpoints,
            Instant::now() + Duration::from_millis(1_500),
            AUTO_PROVIDER_MAX_ATTEMPT_TIMEOUT,
            1_700_000_000,
            &redactor,
        );
        {
            let (lock, cvar) = &*release;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        server.join().unwrap();

        assert!(result.ipv4_error.is_none());
        let v4 = result.ipv4.expect(
            "Cloudflare IPv4 fallback must execute under short total timeout with production cap",
        );
        assert_eq!(v4.ip, "203.0.113.88");
        assert_eq!(v4.country_code.as_deref(), Some("SG"));
        assert_eq!(v4.provider_id, "cloudflare");
    }
}
