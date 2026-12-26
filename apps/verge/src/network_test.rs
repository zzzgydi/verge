use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::domain::{
    Connection, IpEndpointInfo, IpProviderKind, IpProviderSettings, MultiSourceProbe,
    NetworkTestSite, OutboundIpPair, ProxySnapshot, RouteProbeResult, RuleEntry, RunMode,
    RuntimeSettings, SiteRouteKind, classify_route, parse_custom_ip_response, parse_plaintext_ip,
    validate_ip_provider_settings,
};

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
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
pub struct LocalNetworkSnapshot {
    pub interface_name: Option<String>,
    pub wifi_ssid: Option<String>,
    pub lan_ipv4: Option<String>,
    pub local_ipv6: Option<String>,
    pub dns_servers: Vec<String>,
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
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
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

#[derive(Deserialize)]
struct IpinfoPayload {
    ip: Option<String>,
    city: Option<String>,
    country: Option<String>,
    org: Option<String>,
}

pub fn parse_ipinfo_json(body: &str) -> Result<IpEndpointInfo, String> {
    let payload: IpinfoPayload =
        serde_json::from_str(body).map_err(|error| format!("invalid ipinfo response: {error}"))?;
    let ip = payload
        .ip
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "ipinfo response missing ip".to_owned())?;
    let (asn, isp) = split_asn_org(payload.org.as_deref());
    let country_code = payload
        .country
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| !value.is_empty());
    Ok(IpEndpointInfo {
        ip,
        country: None,
        country_code,
        city: payload
            .city
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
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
    let payload: IpwhoPayload =
        serde_json::from_str(body).map_err(|error| format!("invalid ipwho response: {error}"))?;
    if !payload.success {
        return Err(payload
            .message
            .unwrap_or_else(|| "ipwho probe returned failure".into()));
    }
    let ip = payload
        .ip
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "ipwho response missing ip".to_owned())?;
    let (asn, isp) = match payload.connection {
        Some(conn) => {
            let asn = conn.asn.and_then(parse_asn_json_value);
            let isp = conn
                .isp
                .or(conn.org)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            (asn, isp)
        }
        None => (None, None),
    };
    Ok(IpEndpointInfo {
        ip,
        country: payload
            .country
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        country_code: payload
            .country_code
            .map(|value| value.trim().to_ascii_uppercase())
            .filter(|value| !value.is_empty()),
        city: payload
            .city
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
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
    let payload: IpSbPayload =
        serde_json::from_str(body).map_err(|error| format!("invalid ip.sb response: {error}"))?;
    let ip = clean_opt_text(payload.ip)
        .filter(|value| value.parse::<IpAddr>().is_ok())
        .ok_or_else(|| "ip.sb response missing valid ip".to_owned())?;
    let country_code = clean_opt_text(payload.country_code).map(|value| value.to_ascii_uppercase());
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
    let payload: IpApiCoPayload = serde_json::from_str(body)
        .map_err(|error| format!("invalid ipapi.co response: {error}"))?;
    if payload.error {
        return Err(clean_opt_text(payload.message)
            .or_else(|| clean_opt_text(payload.reason))
            .unwrap_or_else(|| "ipapi.co probe returned failure".into()));
    }
    let ip = clean_opt_text(payload.ip)
        .filter(|value| value.parse::<IpAddr>().is_ok())
        .ok_or_else(|| "ipapi.co response missing valid ip".to_owned())?;
    let country_code = clean_opt_text(payload.country_code)
        .or_else(|| {
            clean_opt_text(payload.country)
                .filter(|code| code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        })
        .map(|value| value.to_ascii_uppercase());
    let city = clean_opt_text(payload.city).or_else(|| clean_opt_text(payload.region));
    let mut asn = payload.asn.and_then(parse_asn_json_value);
    let org = clean_opt_text(payload.org);
    let isp = match (asn.is_none(), org) {
        (true, Some(raw)) => {
            let (parsed_asn, parsed_isp) = split_asn_org(Some(&raw));
            asn = parsed_asn;
            parsed_isp
        }
        (false, Some(raw)) => Some(raw),
        (_, None) => None,
    };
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
    if let Some((first, rest)) = trimmed.split_once(' ')
        && first.len() > 2
        && first[..2].eq_ignore_ascii_case("AS")
        && first[2..].bytes().all(|byte| byte.is_ascii_digit())
    {
        let isp = rest.trim();
        return (
            Some(first.to_ascii_uppercase()),
            (!isp.is_empty()).then(|| isp.to_owned()),
        );
    }
    if trimmed.len() > 2
        && trimmed[..2].eq_ignore_ascii_case("AS")
        && trimmed[2..].bytes().all(|byte| byte.is_ascii_digit())
    {
        return (Some(trimmed.to_ascii_uppercase()), None);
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

pub fn probe_multi_source(
    proxy_url: Option<&str>,
    core_running: bool,
    rules: &[RuleEntry],
    proxies: &ProxySnapshot,
    mode: Option<RunMode>,
) -> Vec<MultiSourceProbe> {
    let cf_route = classify_route(rules, proxies, mode, "www.cloudflare.com");
    let ipinfo_route = classify_route(rules, proxies, mode, "ipinfo.io");
    let dns_route = classify_route(rules, proxies, mode, "cloudflare-dns.com");

    std::thread::scope(|scope| {
        let cf_handle = scope.spawn(|| {
            let route_tag = route_tag_for(cf_route.route_kind);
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
        });

        let ipinfo_handle = scope.spawn(|| {
            let route_tag = route_tag_for(ipinfo_route.route_kind);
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
        });

        let dns_handle = scope.spawn(|| {
            let route_tag = route_tag_for(dns_route.route_kind);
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
        });

        vec![
            cf_handle.join().unwrap_or_else(|_| MultiSourceProbe {
                name: "Cloudflare".into(),
                route_tag: "RULE".into(),
                error: Some("Probe failed".into()),
                ..MultiSourceProbe::default()
            }),
            ipinfo_handle.join().unwrap_or_else(|_| MultiSourceProbe {
                name: "IPinfo.io".into(),
                route_tag: "RULE".into(),
                error: Some("Probe failed".into()),
                ..MultiSourceProbe::default()
            }),
            dns_handle.join().unwrap_or_else(|_| MultiSourceProbe {
                name: "DNS".into(),
                route_tag: "RULE".into(),
                error: Some("Probe failed".into()),
                ..MultiSourceProbe::default()
            }),
        ]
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
        let socket = crate::daemon::data_directory()
            .ok()?
            .join("control/mihomo.sock");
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
    let resolved = classify_route(rules, proxies, mode, &site.url);
    let client = match client_for_verge_proxy(proxy_url, core_running) {
        Ok(client) => client,
        Err(error) => {
            return SingleSiteProbeSample {
                site_id: site.id.clone(),
                latency_ms: None,
                ok: false,
                error: Some(error),
                route_kind: resolved.route_kind,
                route_label: resolved.route_label,
            };
        }
    };

    match probe_http_latency(&client, &site.url) {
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
    let worker_count = sites.len().min(MAX_SITE_PROBE_CONCURRENCY);
    let next_index = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let next_index = &next_index;
            let on_sample = &on_sample;
            scope.spawn(move || {
                loop {
                    let index = next_index.fetch_add(1, Ordering::Relaxed);
                    let Some(site) = sites.get(index) else {
                        break;
                    };
                    let sample = probe_site(site, proxy_url, core_running, rules, proxies, mode);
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

#[cfg(target_os = "macos")]
fn detect_interface_ips_macos(interface: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    if interface.is_empty()
        || interface.starts_with('-')
        || !interface
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return (None, None);
    }
    let Ok(output) = std::process::Command::new("/sbin/ifconfig")
        .arg(interface)
        .output()
    else {
        return (None, None);
    };
    if !output.status.success() {
        return (None, None);
    }
    parse_ifconfig_interface_ips(&String::from_utf8_lossy(&output.stdout))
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

pub fn parse_scutil_dns_nameservers(output: &str, primary_interface: Option<&str>) -> Vec<String> {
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

    if let Some(iface) = primary_interface.map(str::trim).filter(|s| !s.is_empty()) {
        // Prefer a default (non-domain-specific) resolver matching the active physical interface:
        // check the scoped section first (accurate even when TUN hijacks resolver #1), then main.
        for scoped_first in [true, false] {
            if let Some(block) = blocks.iter().find(|b| {
                b.scoped_section == scoped_first
                    && !b.has_domain
                    && !b.nameservers.is_empty()
                    && b.interface.as_deref() == Some(iface)
            }) {
                return block.nameservers.clone();
            }
        }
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
fn read_scutil_dns_servers_macos(primary_interface: Option<&str>) -> Vec<String> {
    let Ok(output) = std::process::Command::new("/usr/sbin/scutil")
        .arg("--dns")
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_scutil_dns_nameservers(&String::from_utf8_lossy(&output.stdout), primary_interface)
}

fn read_system_dns_servers(primary_interface: Option<&str>) -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let scutil_servers = read_scutil_dns_servers_macos(primary_interface);
        if !scutil_servers.is_empty() {
            return scutil_servers;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = primary_interface;

    #[cfg(unix)]
    {
        std::fs::read_to_string("/etc/resolv.conf")
            .map(|content| parse_resolv_conf_nameservers(&content))
            .unwrap_or_default()
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

pub fn collect_local_network_info() -> LocalNetworkSnapshot {
    use crate::platform::{MacNetworkContextProvider, NetworkContextProvider as _};

    let context = MacNetworkContextProvider.current();
    let primary_interface = context.primary_interface.clone();
    let interface_name = context.primary_interface.or(context.primary_service);
    let wifi_ssid = context.wifi_ssid;

    #[cfg(target_os = "macos")]
    let (iface_ipv4, iface_ipv6) = primary_interface
        .as_deref()
        .map(detect_interface_ips_macos)
        .unwrap_or((None, None));
    #[cfg(not(target_os = "macos"))]
    let (iface_ipv4, iface_ipv6): (Option<Ipv4Addr>, Option<Ipv6Addr>) = (None, None);

    let lan_ipv4 = iface_ipv4
        .or_else(detect_local_ipv4)
        .map(|ip| ip.to_string());
    let local_ipv6 = iface_ipv6
        .or_else(detect_local_ipv6)
        .map(|ip| ip.to_string());
    let dns_servers = read_system_dns_servers(primary_interface.as_deref());

    LocalNetworkSnapshot {
        interface_name,
        wifi_ssid,
        lan_ipv4,
        local_ipv6,
        dns_servers,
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
    }
}
