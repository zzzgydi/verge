use std::{
    io::Read,
    net::{Ipv4Addr, Ipv6Addr},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::domain::{
    Connection, IpEndpointInfo, MultiSourceProbe, NetworkTestSite, OutboundIpPair, ProxySnapshot,
    RouteProbeResult, RuleEntry, RunMode, RuntimeSettings, SiteRouteKind, classify_route,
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
            let asn = conn.asn.and_then(|value| match value {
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
            });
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
    match build_direct_client(PROBE_TIMEOUT) {
        Ok(client) => probe_outbound_pair_with_client(&client),
        Err(error) => OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error),
        },
    }
}

pub fn probe_proxy_outbound(proxy_url: Option<&str>, core_running: bool) -> OutboundIpPair {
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
        Ok(client) => probe_outbound_pair_with_client(&client),
        Err(error) => OutboundIpPair {
            ipv4: None,
            ipv6: None,
            error: Some(error),
        },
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
}
