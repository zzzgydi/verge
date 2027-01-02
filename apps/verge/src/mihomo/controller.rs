use super::{ControllerEndpoint, endpoint::ControllerStream};
use std::{
    fmt,
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::domain::{
    AppError, ErrorCode, LiveProviderNode, NetworkSettings, ProviderKind, ProviderSummary,
    ProxyDetails, ProxyGroup, ProxySnapshot, RuleEntry, RunMode,
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ControllerRequest {
    pub method: &'static str,
    pub path: String,
    pub body: Option<String>,
    /// Long-running operations supply a total response budget. Connect/write stay bounded.
    pub response_timeout: Option<Duration>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ControllerResponse {
    pub status: u16,
    pub body: String,
}

pub trait ControllerTransport {
    fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError>;
}

pub struct TcpControllerTransport {
    controller: ControllerEndpoint,
    secret: String,
    timeout: Duration,
}

impl TcpControllerTransport {
    #[cfg(unix)]
    pub fn unix(path: std::path::PathBuf, timeout: Duration) -> Result<Self, AppError> {
        let endpoint = ControllerEndpoint::Unix(path);
        if !endpoint.is_local() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "controller socket must be absolute",
            ));
        }
        Ok(Self {
            controller: endpoint,
            secret: String::new(),
            timeout,
        })
    }

    pub fn new(
        controller: SocketAddr,
        secret: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, AppError> {
        if !controller.ip().is_loopback() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo controller must use a loopback address",
            ));
        }
        let secret = secret.into();
        if secret.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo controller secret contains control characters",
            ));
        }
        Ok(Self {
            controller: controller.into(),
            secret,
            timeout,
        })
    }
}

impl ControllerTransport for TcpControllerTransport {
    fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError> {
        if !request.path.starts_with('/') || request.path.contains(['\r', '\n']) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "invalid Mihomo controller request path",
            ));
        }
        let mut stream = self
            .controller
            .connect(self.timeout)
            .map_err(controller_io_error)?;
        let body = request.body.unwrap_or_default();
        write!(
            stream,
            "{} {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            request.method,
            request.path,
            self.controller.host(),
            self.secret,
            body.len(),
            body
        )
        .map_err(controller_io_error)?;
        read_response(
            &mut stream,
            request.response_timeout.unwrap_or(self.timeout),
        )
    }
}

fn read_response(
    stream: &mut ControllerStream,
    timeout: Duration,
) -> Result<ControllerResponse, AppError> {
    #[cfg(unix)]
    stream.set_nonblocking(true).map_err(controller_io_error)?;
    let mut response = Vec::new();
    let deadline = Instant::now() + timeout;
    let mut buffer = [0; 8192];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(controller_io_error(std::io::ErrorKind::TimedOut.into()));
        }
        match stream.wait_readable(remaining) {
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(error) => return Err(controller_io_error(error)),
            Ok(()) => {}
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                response.extend_from_slice(&buffer[..count]);
                if response.len() > 16 * 1024 * 1024 {
                    return Err(controller_error("Mihomo response exceeds 16 MiB"));
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(error) => return Err(controller_io_error(error)),
        }
    }
    parse_http_response(&response)
}

const PUBLIC_DELAY_TEST_URL: &str = "https://www.gstatic.com/generate_204";
const TAILSCALE_LOGIN_PROBE_URL: &str = "http://100.100.100.100/";

fn last_history_delay(history: &serde_json::Value) -> Option<u32> {
    history
        .as_array()
        .and_then(|entries| entries.last())
        .and_then(|entry| entry.get("delay"))
        .and_then(serde_json::Value::as_u64)
        .and_then(|ms| u32::try_from(ms).ok())
}

fn tailscale_public_delay(proxy: &serde_json::Value) -> Option<u32> {
    let Some(extra) = proxy.get("extra").and_then(serde_json::Value::as_object) else {
        return proxy.get("history").and_then(last_history_delay);
    };
    if let Some(delay) = extra
        .get(PUBLIC_DELAY_TEST_URL)
        .and_then(|state| state.get("history"))
        .and_then(last_history_delay)
    {
        return Some(delay);
    }
    extra
        .iter()
        .filter(|(url, _)| url.as_str() != TAILSCALE_LOGIN_PROBE_URL)
        .filter_map(|(_, state)| {
            let last = state.get("history")?.as_array()?.last()?;
            let delay = u32::try_from(last.get("delay")?.as_u64()?).ok()?;
            let time = last
                .get("time")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Some((time, delay))
        })
        .max_by(|(time_a, _), (time_b, _)| time_a.cmp(time_b))
        .map(|(_, delay)| delay)
}

/// Provider nodes store health-check results per probe URL inside `extra`.
/// Fall back to the newest non-zero entry so already-healthy provider nodes
/// display their real latency instead of `None`/0 before a manual test.
fn provider_extra_delay(proxy: &serde_json::Value) -> Option<u32> {
    let extra = proxy.get("extra")?.as_object()?;
    let mut best: Option<(String, u32)> = None;
    for (url, state) in extra {
        if url == TAILSCALE_LOGIN_PROBE_URL {
            continue;
        }
        let entries = state.get("history")?.as_array()?;
        let last = entries.last()?;
        let delay = u32::try_from(last.get("delay")?.as_u64()?).ok()?;
        if delay == 0 {
            continue;
        }
        let time = last
            .get("time")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned();
        if best
            .as_ref()
            .is_none_or(|(best_time, _)| time.as_str() >= best_time.as_str())
        {
            best = Some((time, delay));
        }
    }
    best.map(|(_, delay)| delay)
}

fn provider_vehicle(provider: &serde_json::Value) -> &str {
    provider
        .get("vehicleType")
        .or_else(|| provider.get("type"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Unknown")
}

fn proxy_details(proxy: &serde_json::Value) -> ProxyDetails {
    let flag = |key: &str| {
        proxy
            .get(key)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    let kind = proxy
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Unknown")
        .to_owned();
    let delay = if crate::domain::is_tailscale_proxy_kind(&kind) {
        tailscale_public_delay(proxy)
    } else {
        proxy
            .get("history")
            .and_then(last_history_delay)
            .or_else(|| provider_extra_delay(proxy))
    };
    ProxyDetails {
        provider: None,
        kind,
        udp: proxy.get("udp").and_then(serde_json::Value::as_bool),
        xudp: flag("xudp"),
        tfo: flag("tfo"),
        mptcp: flag("mptcp"),
        smux: flag("smux"),
        hidden: flag("hidden"),
        selected: proxy
            .get("now")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        delay,
        tailscale_exit_node: None,
    }
}

pub struct MihomoClient<T> {
    transport: T,
    runtime_config_path: Option<PathBuf>,
}

impl<T: ControllerTransport> MihomoClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            runtime_config_path: None,
        }
    }

    /// Attach the running core's committed `runtime-config.yaml` path so fields
    /// omitted by Mihomo `GET /configs` (such as `dns.enable` in v1.19.36) fall
    /// back to the active runtime config without reading unapplied settings.
    pub fn with_runtime_config_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.runtime_config_path = Some(path.into());
        self
    }

    pub fn version(&mut self) -> Result<String, AppError> {
        #[derive(Deserialize)]
        struct VersionResponse {
            version: String,
        }
        let response: VersionResponse = self.json("GET", "/version", None)?;
        Ok(response.version)
    }

    /// Read the same metadata as the connection WebSocket, on demand.
    pub fn connections(&mut self) -> Result<crate::domain::ConnectionSnapshot, AppError> {
        let response = self.transport.send(ControllerRequest {
            method: "GET",
            path: "/connections".into(),
            body: None,
            response_timeout: None,
        })?;
        super::realtime::parse_connections(ensure_success(&response)?)
    }

    /// Query the running core's resolver, not the OS resolver or an arbitrary URL.
    pub fn query_dns(&mut self, host: &str, kind: &str) -> Result<serde_json::Value, AppError> {
        if !["A", "AAAA", "CNAME"].contains(&kind) {
            return Err(controller_error("Unsupported DNS query type"));
        }
        let response = self.transport.send(ControllerRequest {
            method: "GET",
            path: format!("/dns/query?name={}&type={kind}", encode_path_segment(host)),
            body: None,
            // Mihomo v1.19.26 allows five seconds for DNS; leave time for its response.
            response_timeout: Some(Duration::from_secs(7)),
        })?;
        serde_json::from_str(ensure_success(&response)?).map_err(controller_data_error)
    }

    pub fn mode(&mut self) -> Result<RunMode, AppError> {
        #[derive(Deserialize)]
        struct ConfigResponse {
            mode: RunMode,
        }
        let response: ConfigResponse = self.json("GET", "/configs", None)?;
        Ok(response.mode)
    }

    pub fn log_level(&mut self) -> Result<String, AppError> {
        #[derive(Deserialize)]
        struct ConfigResponse {
            #[serde(rename = "log-level")]
            log_level: String,
        }
        let response: ConfigResponse = self.json("GET", "/configs", None)?;
        if ["debug", "info", "warning", "error", "silent"].contains(&response.log_level.as_str()) {
            Ok(response.log_level)
        } else {
            Err(controller_error("Mihomo returned an unknown log level"))
        }
    }

    pub fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError> {
        let body = serde_json::to_string(&serde_json::json!({ "mode": mode }))
            .map_err(controller_data_error)?;
        self.empty("PATCH", "/configs", Some(body))
    }

    pub(crate) fn verify_tun(&mut self, device: &str) -> Result<(), AppError> {
        let response: serde_json::Value = self.json("GET", "/configs", None)?;
        let tun = &response["tun"];
        let fd_ok = if cfg!(windows) {
            true
        } else {
            tun["file-descriptor"] == 3
        };
        if tun["enable"] == true && tun["device"] == device && fd_ok {
            Ok(())
        } else {
            Err(controller_error(
                "Mihomo did not start the leased TUN listener",
            ))
        }
    }

    pub fn network_settings(&mut self) -> Result<NetworkSettings, AppError> {
        let response: serde_json::Value = self.json("GET", "/configs", None)?;
        let dns_enabled = match response
            .pointer("/dns/enable")
            .and_then(serde_json::Value::as_bool)
        {
            Some(enabled) => enabled,
            None => self
                .runtime_config_path
                .as_deref()
                .and_then(runtime_config_dns_enabled)
                .unwrap_or(false),
        };
        Ok(NetworkSettings {
            tun_enabled: response
                .pointer("/tun/enable")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            dns_enabled,
            ipv6_enabled: response
                .get("ipv6")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        })
    }

    pub fn set_network_settings(&mut self, settings: &NetworkSettings) -> Result<(), AppError> {
        let body = serde_json::to_string(&serde_json::json!({
            "tun": { "enable": settings.tun_enabled },
            "dns": { "enable": settings.dns_enabled },
            "ipv6": settings.ipv6_enabled,
        }))
        .map_err(controller_data_error)?;
        self.empty("PATCH", "/configs", Some(body))
    }

    pub fn proxy_groups(&mut self) -> Result<ProxySnapshot, AppError> {
        let response: serde_json::Value = self.json("GET", "/proxies", None)?;
        let proxies = response
            .get("proxies")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| controller_error("Mihomo proxies response has no proxies object"))?;
        let mut groups = Vec::new();
        let mut details = std::collections::BTreeMap::new();
        for (name, proxy) in proxies {
            details.insert(name.clone(), proxy_details(proxy));
            let members = proxy
                .get("all")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !proxy.get("all").is_some_and(serde_json::Value::is_array) {
                continue;
            }
            groups.push(ProxyGroup {
                name: name.clone(),
                kind: proxy
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Unknown")
                    .to_owned(),
                selected: proxy
                    .get("now")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                members,
            });
        }
        // Provider-only nodes may be omitted from /proxies. Resolve unique names;
        // ambiguous or unavailable details remain unknown instead of guessing capabilities.
        let missing: std::collections::HashSet<_> = groups
            .iter()
            .flat_map(|g| &g.members)
            .filter(|name| !details.contains_key(*name))
            .cloned()
            .collect();
        if !missing.is_empty()
            && let Ok(response) = self.json::<serde_json::Value>("GET", "/providers/proxies", None)
        {
            let mut candidates = std::collections::HashMap::new();
            if let Some(providers) = response
                .get("providers")
                .and_then(serde_json::Value::as_object)
            {
                for (provider_name, provider) in providers {
                    if provider_vehicle(provider).eq_ignore_ascii_case("Compatible") {
                        continue;
                    }
                    for proxy in provider
                        .get("proxies")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(name) = proxy
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .filter(|name| missing.contains(*name))
                        {
                            candidates
                                .entry(name.to_owned())
                                .and_modify(|value| *value = None)
                                .or_insert_with(|| {
                                    Some(ProxyDetails {
                                        provider: Some(provider_name.clone()),
                                        ..proxy_details(proxy)
                                    })
                                });
                        }
                    }
                }
            }
            details.extend(
                candidates
                    .into_iter()
                    .filter_map(|(name, details)| details.map(|details| (name, details))),
            );
        }
        groups.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(ProxySnapshot {
            groups,
            proxies: details,
        })
    }

    pub fn rules(&mut self) -> Result<Vec<RuleEntry>, AppError> {
        #[derive(Deserialize)]
        struct RulesResponse {
            rules: Vec<RawRule>,
        }
        #[derive(Deserialize)]
        struct RawRule {
            #[serde(rename = "type")]
            kind: String,
            #[serde(default)]
            payload: String,
            proxy: String,
            #[serde(default)]
            size: i64,
        }
        let response: RulesResponse = self.json("GET", "/rules", None)?;
        Ok(response
            .rules
            .into_iter()
            .map(|rule| RuleEntry {
                kind: rule.kind,
                payload: rule.payload,
                proxy: rule.proxy,
                size: rule.size,
            })
            .collect())
    }

    pub fn providers(&mut self) -> Result<Vec<ProviderSummary>, AppError> {
        let mut providers = self.providers_at("/providers/proxies", ProviderKind::Proxy)?;
        providers.extend(self.providers_at("/providers/rules", ProviderKind::Rule)?);
        providers.sort_by(|left, right| {
            format!("{:?}:{}", left.kind, left.name)
                .cmp(&format!("{:?}:{}", right.kind, right.name))
        });
        Ok(providers)
    }

    /// Fetch strictly read-only live proxy nodes from Mihomo `GET /providers/proxies`.
    /// Skips Mihomo's synthetic `"Compatible"` default provider (which mirrors static
    /// `proxies[]`) so static subscription nodes are never duplicated as provider nodes.
    pub fn proxy_provider_nodes(&mut self) -> Result<Vec<LiveProviderNode>, AppError> {
        let response: serde_json::Value = self.json("GET", "/providers/proxies", None)?;
        let providers = response
            .get("providers")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| controller_error("Mihomo provider response has no providers object"))?;
        let mut nodes = Vec::new();
        for (provider_name, provider) in providers {
            let vehicle = provider_vehicle(provider);
            if vehicle.eq_ignore_ascii_case("Compatible") {
                continue;
            }
            for proxy in provider
                .get("proxies")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = proxy
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let details = proxy_details(proxy);
                nodes.push(LiveProviderNode {
                    provider: provider_name.clone(),
                    vehicle: vehicle.to_owned(),
                    name: name.to_owned(),
                    protocol: details.kind,
                    udp: details.udp,
                    delay: details.delay,
                });
            }
        }
        nodes.sort_by(|a, b| {
            a.provider
                .cmp(&b.provider)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(nodes)
    }

    pub fn update_provider(&mut self, kind: ProviderKind, name: &str) -> Result<(), AppError> {
        if name.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "provider name is empty",
            ));
        }
        let category = match kind {
            ProviderKind::Proxy => "proxies",
            ProviderKind::Rule => "rules",
        };
        let response = self.transport.send(ControllerRequest {
            method: "PUT",
            path: format!("/providers/{category}/{}", encode_path_segment(name)),
            body: None,
            // Remote HTTP providers may take longer than the 2s local controller timeout to fetch.
            response_timeout: Some(Duration::from_secs(30)),
        })?;
        ensure_success(&response).map(|_| ())
    }

    fn providers_at(
        &mut self,
        path: &str,
        kind: ProviderKind,
    ) -> Result<Vec<ProviderSummary>, AppError> {
        let response: serde_json::Value = self.json("GET", path, None)?;
        let providers = response
            .get("providers")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| controller_error("Mihomo provider response has no providers object"))?;
        Ok(providers
            .iter()
            .map(|(name, provider)| ProviderSummary {
                name: name.clone(),
                kind,
                vehicle: provider
                    .get("vehicleType")
                    .or_else(|| provider.get("type"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Unknown")
                    .to_owned(),
                updated_at: provider
                    .get("updatedAt")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                item_count: provider
                    .get("proxies")
                    .and_then(serde_json::Value::as_array)
                    .map(Vec::len)
                    .or_else(|| {
                        provider
                            .get("ruleCount")
                            .and_then(serde_json::Value::as_u64)
                            .and_then(|count| usize::try_from(count).ok())
                    })
                    .unwrap_or(0),
            })
            .collect())
    }

    pub fn select_proxy(&mut self, group: &str, proxy: &str) -> Result<(), AppError> {
        let group = encode_path_segment(group);
        let body = serde_json::to_string(&serde_json::json!({ "name": proxy }))
            .map_err(controller_data_error)?;
        self.empty("PUT", &format!("/proxies/{group}"), Some(body))
    }

    pub fn delay(&mut self, proxy: &str, test_url: &str, timeout_ms: u32) -> Result<u32, AppError> {
        self.request_delay(None, proxy, test_url, timeout_ms)
    }

    /// Test delay of a single read-only proxy node inside a Mihomo proxy provider
    /// via `GET /providers/proxies/{provider}/{proxy}/healthcheck`.
    /// Never modifies production proxy groups or selectors.
    pub fn provider_proxy_delay(
        &mut self,
        provider: &str,
        proxy: &str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Result<u32, AppError> {
        if provider.trim().is_empty() || provider.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "provider name is empty or contains control characters",
            ));
        }
        if proxy.trim().is_empty() || proxy.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "provider proxy name is empty or contains control characters",
            ));
        }
        self.request_delay(Some(provider), proxy, test_url, timeout_ms)
    }

    fn request_delay(
        &mut self,
        provider: Option<&str>,
        proxy: &str,
        test_url: &str,
        timeout_ms: u32,
    ) -> Result<u32, AppError> {
        #[derive(Deserialize)]
        struct DelayResponse {
            delay: u32,
        }
        if !(test_url.starts_with("http://") || test_url.starts_with("https://")) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "delay test URL must use HTTP or HTTPS",
            ));
        }
        if !(1..=60_000).contains(&timeout_ms) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "delay test timeout must be between 1 and 60000 ms",
            ));
        }
        let proxy_segment = encode_path_segment(proxy);
        let url = utf8_percent_encode(test_url, NON_ALPHANUMERIC);
        let response_timeout = Some(
            Duration::from_millis(u64::from(timeout_ms)) + Duration::from_secs(2),
        );
        let primary_path = if let Some(provider) = provider {
            let provider = encode_path_segment(provider);
            format!(
                "/providers/proxies/{provider}/{proxy_segment}/healthcheck?timeout={timeout_ms}&url={url}"
            )
        } else {
            format!("/proxies/{proxy_segment}/delay?timeout={timeout_ms}&url={url}")
        };
        let mut response = self.transport.send(ControllerRequest {
            method: "GET",
            path: primary_path,
            body: None,
            // Allow Mihomo to finish its node test and return the result (including timeout).
            response_timeout,
        })?;
        // Provider-only nodes are omitted from Mihomo's /proxies map. When the
        // primary endpoint returns 404, resolve the owning provider from
        // /providers/proxies (unique match) and retry the healthcheck endpoint.
        if response.status == 404 {
            let fallback_provider = if let Some(provider) = provider {
                Some(provider.to_owned())
            } else {
                self.resolve_provider_for_proxy(proxy)
            };
            if let Some(provider) = fallback_provider {
                let provider = encode_path_segment(&provider);
                let fallback_path = format!(
                    "/providers/proxies/{provider}/{proxy_segment}/healthcheck?timeout={timeout_ms}&url={url}"
                );
                let retry = self.transport.send(ControllerRequest {
                    method: "GET",
                    path: fallback_path,
                    body: None,
                    response_timeout,
                })?;
                response = retry;
            }
        }
        if !(200..300).contains(&response.status) {
            return Err(AppError::new(
                if response.status == 504 {
                    ErrorCode::RequestTimeout
                } else {
                    ErrorCode::ProxyDelayFailed
                },
                format!(
                    "{} delay test returned HTTP {}: {}",
                    if provider.is_some() {
                        "Provider proxy"
                    } else {
                        "Proxy"
                    },
                    response.status,
                    response.body.trim()
                ),
            ));
        }
        let response: DelayResponse = serde_json::from_str(&response.body).map_err(|error| {
            AppError::new(
                ErrorCode::ProxyDelayFailed,
                format!(
                    "Invalid {}proxy delay response: {error}",
                    if provider.is_some() { "provider " } else { "" }
                ),
            )
        })?;
        Ok(response.delay)
    }

    /// Resolve the unique provider owning a provider-only proxy by name.
    /// Returns `None` when the proxy is absent or ambiguous across providers.
    fn resolve_provider_for_proxy(&mut self, proxy: &str) -> Option<String> {
        let response = self
            .json::<serde_json::Value>("GET", "/providers/proxies", None)
            .ok()?;
        let providers = response.get("providers")?.as_object()?;
        let mut found: Option<String> = None;
        for (provider_name, provider) in providers {
            if provider_vehicle(provider).eq_ignore_ascii_case("Compatible") {
                continue;
            }
            let contains = provider
                .get("proxies")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("name").and_then(serde_json::Value::as_str) == Some(proxy)
                    })
                });
            if contains {
                if found.is_some() {
                    return None;
                }
                found = Some(provider_name.clone());
            }
        }
        found
    }

    pub fn close_all_connections(&mut self) -> Result<(), AppError> {
        self.empty("DELETE", "/connections", None)
    }

    pub fn close_connection(&mut self, id: &str) -> Result<(), AppError> {
        if id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "connection id is empty",
            ));
        }
        self.empty(
            "DELETE",
            &format!("/connections/{}", encode_path_segment(id)),
            None,
        )
    }

    fn empty(
        &mut self,
        method: &'static str,
        path: &str,
        body: Option<String>,
    ) -> Result<(), AppError> {
        let response = self.transport.send(ControllerRequest {
            method,
            path: path.to_owned(),
            body,
            response_timeout: None,
        })?;
        ensure_success(&response).map(|_| ())
    }

    fn json<D: for<'de> Deserialize<'de>>(
        &mut self,
        method: &'static str,
        path: &str,
        body: Option<String>,
    ) -> Result<D, AppError> {
        let response = self.transport.send(ControllerRequest {
            method,
            path: path.to_owned(),
            body,
            response_timeout: None,
        })?;
        serde_json::from_str(ensure_success(&response)?).map_err(controller_data_error)
    }
}

fn parse_http_response(response: &[u8]) -> Result<ControllerResponse, AppError> {
    let separator = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| controller_error("invalid HTTP response from Mihomo"))?;
    let head = std::str::from_utf8(&response[..separator]).map_err(controller_data_error)?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| controller_error("invalid HTTP status from Mihomo"))?;
    let encoded_body = &response[separator + 4..];
    let body = if head.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("transfer-encoding")
                && value
                    .split(',')
                    .any(|encoding| encoding.trim().eq_ignore_ascii_case("chunked"))
        })
    }) {
        String::from_utf8(decode_chunked(encoded_body)?).map_err(controller_data_error)?
    } else {
        String::from_utf8(encoded_body.to_vec()).map_err(controller_data_error)?
    };
    Ok(ControllerResponse { status, body })
}

fn decode_chunked(mut encoded: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut decoded = Vec::new();
    loop {
        let line_end = encoded
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| controller_error("invalid chunked response from Mihomo"))?;
        let size_text = std::str::from_utf8(&encoded[..line_end])
            .map_err(controller_data_error)?
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let size = usize::from_str_radix(size_text, 16).map_err(controller_data_error)?;
        encoded = &encoded[line_end + 2..];
        if size == 0 {
            return Ok(decoded);
        }
        if encoded.len() < size + 2 || &encoded[size..size + 2] != b"\r\n" {
            return Err(controller_error("truncated chunked response from Mihomo"));
        }
        decoded.extend_from_slice(&encoded[..size]);
        encoded = &encoded[size + 2..];
    }
}

fn runtime_config_dns_enabled(path: &Path) -> Option<bool> {
    #[derive(Deserialize)]
    struct RuntimeConfig {
        dns: Option<Dns>,
    }
    #[derive(Deserialize)]
    struct Dns {
        enable: Option<bool>,
    }

    let bytes = crate::config::read_bounded(path, 16 * 1024 * 1024).ok()?;
    serde_yaml::from_slice::<RuntimeConfig>(&bytes)
        .ok()?
        .dns?
        .enable
}

fn ensure_success(response: &ControllerResponse) -> Result<&str, AppError> {
    if (200..300).contains(&response.status) {
        Ok(&response.body)
    } else {
        Err(controller_error(format!(
            "Mihomo controller returned HTTP {}: {}",
            response.status,
            response.body.trim()
        )))
    }
}

fn encode_path_segment(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

fn controller_io_error(error: std::io::Error) -> AppError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        AppError::new(
            ErrorCode::RequestTimeout,
            "Timed out waiting for Mihomo controller response",
        )
    } else {
        controller_error(error.to_string())
    }
}

fn controller_data_error(error: impl fmt::Display) -> AppError {
    controller_error(format!("invalid Mihomo controller response: {error}"))
}

fn controller_error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::CoreUnavailable, message)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    struct FakeTransport {
        responses: VecDeque<ControllerResponse>,
        requests: Vec<ControllerRequest>,
    }

    impl FakeTransport {
        fn new(responses: impl IntoIterator<Item = ControllerResponse>) -> Self {
            Self {
                responses: responses.into_iter().collect(),
                requests: Vec::new(),
            }
        }
    }

    impl ControllerTransport for FakeTransport {
        fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError> {
            self.requests.push(request);
            Ok(self.responses.pop_front().unwrap())
        }
    }

    fn response(status: u16, body: &str) -> ControllerResponse {
        ControllerResponse {
            status,
            body: body.into(),
        }
    }

    #[test]
    fn effective_log_level_accepts_only_mihomo_levels() {
        for level in ["debug", "info", "warning", "error", "silent"] {
            let mut client = MihomoClient::new(FakeTransport::new([response(
                200,
                &format!(r#"{{"log-level":"{level}"}}"#),
            )]));
            assert_eq!(client.log_level().unwrap(), level);
            assert_eq!(client.transport.requests[0].path, "/configs");
        }
        let mut client = MihomoClient::new(FakeTransport::new([response(
            200,
            r#"{"log-level":"trace"}"#,
        )]));
        assert!(client.log_level().is_err());
    }

    #[test]
    fn mode_contract_uses_configs_patch() {
        let transport = FakeTransport::new([response(204, "")]);
        let mut client = MihomoClient::new(transport);
        client.set_mode(RunMode::Global).unwrap();
        let request = &client.transport.requests[0];
        assert_eq!(request.method, "PATCH");
        assert_eq!(request.path, "/configs");
        assert_eq!(request.body.as_deref(), Some(r#"{"mode":"global"}"#));
    }

    #[test]
    fn network_settings_round_trip_through_configs_contract() {
        let transport = FakeTransport::new([
            response(
                200,
                r#"{"tun":{"enable":true},"dns":{"enable":true},"ipv6":false}"#,
            ),
            response(204, ""),
        ]);
        let mut client = MihomoClient::new(transport);
        assert_eq!(
            client.network_settings().unwrap(),
            NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            }
        );
        client
            .set_network_settings(&NetworkSettings {
                tun_enabled: false,
                dns_enabled: true,
                ipv6_enabled: true,
            })
            .unwrap();
        let request = &client.transport.requests[1];
        assert_eq!(request.method, "PATCH");
        assert_eq!(request.path, "/configs");
        let body: serde_json::Value =
            serde_json::from_str(request.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["tun"]["enable"], false);
        assert_eq!(body["dns"]["enable"], true);
        assert_eq!(body["ipv6"], true);
    }

    #[test]
    fn network_settings_uses_committed_dns_only_when_controller_omits_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime-config.yaml");
        let transport = FakeTransport::new([
            response(200, r#"{"tun":{"enable":true}}"#),
            response(200, r#"{"dns":{"enable":false}}"#),
            response(200, r#"{"dns":{"enable":true}}"#),
            response(200, r#"{"dns":{}}"#),
            response(200, "{}"),
            response(200, "{}"),
        ]);
        let mut client = MihomoClient::new(transport).with_runtime_config_path(&path);
        std::fs::write(&path, "dns: {enable: true}\n").unwrap();
        let settings = client.network_settings().unwrap();
        assert!(settings.tun_enabled && settings.dns_enabled);
        assert!(!client.network_settings().unwrap().dns_enabled);
        std::fs::write(&path, "dns: {enable: false}\n").unwrap();
        assert!(client.network_settings().unwrap().dns_enabled);
        assert!(!client.network_settings().unwrap().dns_enabled);
        std::fs::write(&path, "mode: rule\n").unwrap();
        assert!(!client.network_settings().unwrap().dns_enabled);
        std::fs::remove_file(&path).unwrap();
        assert!(!client.network_settings().unwrap().dns_enabled);
    }

    #[test]
    fn proxies_contract_extracts_groups() {
        let transport = FakeTransport::new([response(
            200,
            r#"{"proxies":{"Node":{"type":"Shadowsocks"},"DIRECT":{"type":"Direct"},"Select":{"type":"Selector","now":"Node","all":["Node","DIRECT"]}}}"#,
        )]);
        let mut client = MihomoClient::new(transport);
        assert_eq!(
            client.proxy_groups().unwrap().groups,
            [ProxyGroup {
                name: "Select".into(),
                kind: "Selector".into(),
                selected: Some("Node".into()),
                members: vec!["Node".into(), "DIRECT".into()],
            }]
        );
    }

    #[test]
    fn proxy_snapshot_keeps_protocol_capabilities_provider_nodes_and_empty_groups() {
        let transport = FakeTransport::new([
            response(
                200,
                r#"{"proxies":{"Route":{"type":"Selector","now":"Remote","all":["Remote","Ambiguous","Missing"]},"Empty":{"type":"Selector","all":[]},"Core":{"type":"VLESS","udp":false,"tfo":true,"history":[{"delay":8},{"delay":0}]}}}"#,
            ),
            response(
                200,
                r#"{"providers":{
                    "one":{"vehicleType":"HTTP","proxies":[
                        {"name":"Remote","type":"Hysteria2","udp":true,"xudp":true,"smux":true},
                        {"name":"Core","type":"Trojan"},{"name":"Ambiguous","type":"Trojan"}]},
                    "two":{"proxies":[{"name":"Ambiguous","type":"Shadowsocks"}]},
                    "default":{"vehicleType":"Compatible","proxies":[{"name":"Remote"},{"name":"Missing"}]}
                }}"#,
            ),
        ]);
        let snapshot = MihomoClient::new(transport).proxy_groups().unwrap();
        assert_eq!(snapshot.groups.len(), 2);
        assert!(
            snapshot
                .groups
                .iter()
                .any(|g| g.name == "Empty" && g.members.is_empty())
        );
        assert_eq!(snapshot.delay_provider("Core").unwrap(), None);
        assert_eq!(snapshot.delay_provider("Remote").unwrap(), Some("one"));
        assert_eq!(snapshot.delay_provider("Ambiguous").unwrap(), None);
        assert_eq!(snapshot.delay_provider("Missing").unwrap(), None);
        assert_eq!(snapshot.proxies["Core"].udp, Some(false));
        assert_eq!(snapshot.proxies["Core"].delay, Some(0));
        assert!(snapshot.proxies["Core"].tfo);
        assert_eq!(snapshot.proxies["Remote"].kind, "Hysteria2");
        assert_eq!(snapshot.proxies["Remote"].udp, Some(true));
        assert!(snapshot.proxies["Remote"].xudp && snapshot.proxies["Remote"].smux);
        assert!(!snapshot.proxies.contains_key("Ambiguous"));
        assert!(!snapshot.proxies.contains_key("Missing"));
    }

    #[test]
    fn tailscale_proxy_delay_ignores_quad100_login_probe_history() {
        let transport = FakeTransport::new([response(
            200,
            r#"{"proxies":{
                "Quad100Only":{"type":"Tailscale","history":[{"time":"2026-12-23T01:00:00Z","delay":1}],"extra":{"http://100.100.100.100/":{"alive":true,"history":[{"time":"2026-12-23T01:00:00Z","delay":1}]}}},
                "Quad100Failed":{"type":"Tailscale","history":[{"time":"2026-12-23T01:00:00Z","delay":0}],"extra":{"http://100.100.100.100/":{"alive":false,"history":[{"time":"2026-12-23T01:00:00Z","delay":0}]}}},
                "WithPublicSuccess":{"type":"Tailscale","history":[{"time":"2026-12-23T01:01:00Z","delay":0}],"extra":{"https://www.gstatic.com/generate_204":{"alive":true,"history":[{"time":"2026-12-23T01:00:30Z","delay":85}]},"http://100.100.100.100/":{"alive":false,"history":[{"time":"2026-12-23T01:01:00Z","delay":0}]}}},
                "WithPublicFailure":{"type":"Tailscale","history":[{"time":"2026-12-23T01:01:00Z","delay":1}],"extra":{"https://www.gstatic.com/generate_204":{"alive":false,"history":[{"time":"2026-12-23T01:00:30Z","delay":0}]},"http://100.100.100.100/":{"alive":true,"history":[{"time":"2026-12-23T01:01:00Z","delay":1}]}}},
                "WithCustomPublic":{"type":"Tailscale","history":[{"time":"2026-12-23T01:01:00Z","delay":1}],"extra":{"https://cp.cloudflare.com/generate_204":{"alive":true,"history":[{"time":"2026-12-23T01:00:40Z","delay":64}]},"http://100.100.100.100/":{"alive":true,"history":[{"time":"2026-12-23T01:01:00Z","delay":1}]}}}
            }}"#,
        )]);
        let snapshot = MihomoClient::new(transport).proxy_groups().unwrap();
        assert_eq!(snapshot.proxies["Quad100Only"].delay, None);
        assert_eq!(snapshot.proxies["Quad100Failed"].delay, None);
        assert_eq!(snapshot.proxies["WithPublicSuccess"].delay, Some(85));
        assert_eq!(snapshot.proxies["WithPublicFailure"].delay, Some(0));
        assert_eq!(snapshot.proxies["WithCustomPublic"].delay, Some(64));
    }

    #[test]
    fn close_all_connections_uses_collection_delete_and_reports_failure() {
        let mut client = MihomoClient::new(FakeTransport::new([
            response(204, ""),
            response(500, "failed"),
        ]));
        client.close_all_connections().unwrap();
        assert_eq!(client.transport.requests[0].method, "DELETE");
        assert_eq!(client.transport.requests[0].path, "/connections");
        assert!(client.close_all_connections().is_err());
    }

    #[test]
    fn dns_queries_have_a_separate_response_budget() {
        let mut client = MihomoClient::new(FakeTransport::new([
            response(200, r#"{"Status":0,"Answer":[{"data":"203.0.113.42"}]}"#),
            response(200, r#"{"Status":3}"#),
            response(504, "DNS timed out"),
            response(200, r#"{"version":"test"}"#),
        ]));
        let answer = client.query_dns("example.test", "A").unwrap();
        assert_eq!(answer["Answer"][0]["data"], "203.0.113.42");
        assert_eq!(
            client.query_dns("missing.test", "AAAA").unwrap()["Status"],
            3
        );
        assert!(client.query_dns("slow.test", "CNAME").is_err());
        assert!(client.query_dns("example.test", "TXT").is_err());
        assert_eq!(client.version().unwrap(), "test");
        let requests = &client.transport.requests;
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].path, "/dns/query?name=example%2Etest&type=A");
        assert!(requests[..3].iter().all(|request| {
            request.method == "GET"
                && request.body.is_none()
                && request.response_timeout == Some(Duration::from_secs(7))
        }));
        assert_eq!(requests[3].response_timeout, None);
    }

    #[test]
    fn connections_checks_http_status_before_decoding_the_snapshot() {
        let body = r#"{"uploadTotal":7,"downloadTotal":9,"connections":[{"id":"one"}]}"#;
        let mut client = MihomoClient::new(FakeTransport::new([
            response(503, body),
            response(200, body),
        ]));
        assert!(client.connections().is_err());
        let snapshot = client.connections().unwrap();
        assert_eq!(snapshot.connection_count, 1);
        assert_eq!(snapshot.connections[0].id, "one");
        assert_eq!(client.transport.requests[1].path, "/connections");
    }

    #[test]
    fn selection_and_delay_encode_untrusted_url_parts() {
        let transport = FakeTransport::new([
            response(204, ""),
            response(200, r#"{"delay":42}"#),
            response(204, ""),
        ]);
        let mut client = MihomoClient::new(transport);
        client.select_proxy("Auto / Select", "Node A").unwrap();
        assert_eq!(
            client
                .delay("Node A", "https://example.com/generate_204", 5_000)
                .unwrap(),
            42
        );
        assert_eq!(
            client.transport.requests[0].path,
            "/proxies/Auto%20%2F%20Select"
        );
        assert_eq!(client.transport.requests[0].response_timeout, None);
        assert_eq!(
            client.transport.requests[1].response_timeout,
            Some(Duration::from_secs(7))
        );
        assert!(
            client.transport.requests[1]
                .path
                .starts_with("/proxies/Node%20A/delay?")
        );
        assert!(
            client.transport.requests[1]
                .path
                .contains("https%3A%2F%2Fexample")
        );
        client.close_connection("id / 1").unwrap();
        assert_eq!(client.transport.requests[2].method, "DELETE");
        assert_eq!(client.transport.requests[2].response_timeout, None);
        assert_eq!(
            client.transport.requests[2].path,
            "/connections/id%20%2F%201"
        );
        assert_eq!(
            client.close_connection("").unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn delay_rejections_are_not_core_unavailable() {
        for (status, body, code) in [
            (504, r#"{"message":"Timeout"}"#, ErrorCode::RequestTimeout),
            (
                503,
                r#"{"message":"An error occurred in the delay test"}"#,
                ErrorCode::ProxyDelayFailed,
            ),
            (
                404,
                r#"{"message":"Proxy not found"}"#,
                ErrorCode::ProxyDelayFailed,
            ),
            (200, r#"{"delay":"invalid"}"#, ErrorCode::ProxyDelayFailed),
        ] {
            let mut client = MihomoClient::new(FakeTransport::new([response(status, body)]));
            assert_eq!(
                client
                    .delay("node", "https://example.invalid", 5000)
                    .unwrap_err()
                    .code,
                code
            );
        }
        let mut client = MihomoClient::new(FakeTransport::new([]));
        for timeout in [0, 60_001, u32::MAX] {
            assert_eq!(
                client
                    .delay("node", "https://example.invalid", timeout)
                    .unwrap_err()
                    .code,
                ErrorCode::InvalidInput
            );
        }
        assert!(client.transport.requests.is_empty());
    }

    #[test]
    fn socket_deadlines_are_distinct_from_connection_failure() {
        for kind in [std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut] {
            assert_eq!(
                controller_io_error(std::io::Error::from(kind)).code,
                ErrorCode::RequestTimeout
            );
        }
        assert_eq!(
            controller_io_error(std::io::Error::from(std::io::ErrorKind::ConnectionRefused)).code,
            ErrorCode::CoreUnavailable
        );
    }

    #[test]
    fn tcp_transport_reports_expired_response_deadline() {
        use std::{
            io::{BufRead, BufReader},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(300));
        });
        let transport =
            TcpControllerTransport::new(address, "", Duration::from_millis(50)).unwrap();
        let result = MihomoClient::new(transport).version();
        server.join().unwrap();
        assert_eq!(result.unwrap_err().code, ErrorCode::RequestTimeout);
    }

    #[cfg(unix)]
    #[test]
    fn closed_unix_peer_still_delivers_buffered_response() {
        use std::os::unix::net::UnixStream;

        let (client, mut server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        server
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"version\":\"test\"}",
            )
            .unwrap();
        drop(server);

        let response =
            read_response(&mut ControllerStream::Unix(client), Duration::from_secs(2)).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, r#"{"version":"test"}"#);
    }

    #[cfg(unix)]
    #[test]
    fn unix_response_budget_expires_while_peer_drips_bytes() {
        use std::{os::unix::net::UnixStream, thread};

        let (client, mut server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let sender = thread::spawn(move || {
            for _ in 0..4 {
                if server.write_all(b"a").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
        let error = read_response(
            &mut ControllerStream::Unix(client),
            Duration::from_millis(150),
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::RequestTimeout);
        sender.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires MIHOMO_SOCKET pointing to a running Mihomo controller"]
    fn running_mihomo_unix_responses_survive_peer_close() {
        let path = std::env::var_os("MIHOMO_SOCKET").expect("MIHOMO_SOCKET is required");
        let transport = TcpControllerTransport::unix(path.into(), Duration::from_secs(2)).unwrap();
        let mut client = MihomoClient::new(transport);
        for _ in 0..20 {
            assert!(!client.version().unwrap().is_empty());
            client.proxy_groups().unwrap();
            client.rules().unwrap();
        }
    }

    #[test]
    fn response_budget_expires_even_when_server_keeps_sending() {
        use std::{net::TcpListener, thread};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                    .unwrap();
                for byte in b"{\"version\":\"test\"}" {
                    thread::sleep(Duration::from_millis(35));
                    if stream.write_all(&[*byte]).is_err() {
                        break;
                    }
                }
            }
        });
        let mut transport =
            TcpControllerTransport::new(address, "", Duration::from_millis(150)).unwrap();
        for response_timeout in [None, Some(Duration::from_millis(150))] {
            let result = transport.send(ControllerRequest {
                method: "GET",
                path: "/version".into(),
                body: None,
                response_timeout,
            });
            assert_eq!(result.unwrap_err().code, ErrorCode::RequestTimeout);
        }
        server.join().unwrap();
    }

    #[test]
    fn controller_errors_keep_status_and_body() {
        let transport = FakeTransport::new([response(401, r#"{"message":"Unauthorized"}"#)]);
        let mut client = MihomoClient::new(transport);
        let error = client.version().unwrap_err();
        assert!(error.message.contains("401"));
        assert!(error.message.contains("Unauthorized"));
    }

    #[test]
    fn rules_and_providers_use_mihomo_contracts() {
        let transport = FakeTransport::new([
            response(
                200,
                r#"{"rules":[{"type":"DomainSuffix","payload":"example.com","proxy":"Proxy","size":7}]}"#,
            ),
            response(
                200,
                r#"{"providers":{"nodes":{"vehicleType":"HTTP","updatedAt":"now","proxies":[{},{}]}}}"#,
            ),
            response(
                200,
                r#"{"providers":{"ads":{"vehicleType":"File","updatedAt":"then","ruleCount":9}}}"#,
            ),
            response(204, ""),
        ]);
        let mut client = MihomoClient::new(transport);
        assert_eq!(
            client.rules().unwrap(),
            [RuleEntry {
                kind: "DomainSuffix".into(),
                payload: "example.com".into(),
                proxy: "Proxy".into(),
                size: 7,
            }]
        );
        let providers = client.providers().unwrap();
        assert_eq!(providers.len(), 2);
        assert!(providers.iter().any(|provider| {
            provider.name == "nodes"
                && provider.kind == ProviderKind::Proxy
                && provider.item_count == 2
        }));
        assert!(providers.iter().any(|provider| {
            provider.name == "ads"
                && provider.kind == ProviderKind::Rule
                && provider.item_count == 9
        }));
        client
            .update_provider(ProviderKind::Rule, "ads / rules")
            .unwrap();
        assert_eq!(
            client.transport.requests[3].path,
            "/providers/rules/ads%20%2F%20rules"
        );
        assert_eq!(
            client.transport.requests[3].response_timeout,
            Some(Duration::from_secs(30))
        );
    }

    #[test]
    fn http_parser_decodes_chunked_json_body() {
        let response = parse_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"ok\":t\r\n4\r\nrue}\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, r#"{"ok":true}"#);
    }

    #[test]
    fn http_parser_rejects_truncated_chunks() {
        let error = parse_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc\r\n",
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::CoreUnavailable);
    }

    #[test]
    fn proxy_provider_nodes_skips_compatible_and_returns_readonly_nodes() {
        let transport = FakeTransport::new([response(
            200,
            r#"{"providers":{
                "default":{"vehicleType":"Compatible","proxies":[{"name":"Static-HK","type":"Shadowsocks"}]},
                "hk-provider":{"vehicleType":"HTTP","proxies":[
                    {"name":"HK-IEPL-01","type":"Vless","udp":true,"history":[{"delay":42}]},
                    {"name":"HK-IEPL-02","type":"Trojan","udp":false}
                ]},
                "local-file":{"vehicleType":"File","proxies":[
                    {"name":"JP-File-01","type":"Shadowsocks","udp":true}
                ]}
            }}"#,
        )]);
        let mut client = MihomoClient::new(transport);
        let nodes = client.proxy_provider_nodes().unwrap();
        assert_eq!(nodes.len(), 3);
        assert!(nodes.iter().all(|n| n.provider != "default"));
        assert_eq!(nodes[0].provider, "hk-provider");
        assert_eq!(nodes[0].name, "HK-IEPL-01");
        assert_eq!(nodes[0].protocol, "Vless");
        assert_eq!(nodes[0].udp, Some(true));
        assert_eq!(nodes[0].delay, Some(42));
        assert_eq!(nodes[1].name, "HK-IEPL-02");
        assert_eq!(nodes[2].provider, "local-file");
        assert_eq!(nodes[2].name, "JP-File-01");
    }

    #[test]
    fn provider_proxy_delay_uses_native_provider_healthcheck_contract() {
        let transport = FakeTransport::new([
            response(200, r#"{"delay":73}"#),
            response(504, r#"{"message":"Timeout"}"#),
            response(404, r#"{"message":"Proxy not found"}"#),
        ]);
        let mut client = MihomoClient::new(transport);

        let delay = client
            .provider_proxy_delay(
                "hk / pool",
                "HK:01 专线",
                "https://www.gstatic.com/generate_204",
                5_000,
            )
            .unwrap();
        assert_eq!(delay, 73);
        let req = &client.transport.requests[0];
        assert_eq!(req.method, "GET");
        assert_eq!(
            req.path,
            format!(
                "/providers/proxies/{}/{}/healthcheck?timeout=5000&url={}",
                encode_path_segment("hk / pool"),
                encode_path_segment("HK:01 专线"),
                utf8_percent_encode("https://www.gstatic.com/generate_204", NON_ALPHANUMERIC)
            )
        );
        assert_eq!(req.response_timeout, Some(Duration::from_secs(7)));

        let timeout_err = client
            .provider_proxy_delay("hk", "HK-01", "https://www.gstatic.com/generate_204", 5_000)
            .unwrap_err();
        assert_eq!(timeout_err.code, ErrorCode::RequestTimeout);

        let missing_err = client
            .provider_proxy_delay(
                "hk",
                "Missing",
                "https://www.gstatic.com/generate_204",
                5_000,
            )
            .unwrap_err();
        assert_eq!(missing_err.code, ErrorCode::ProxyDelayFailed);

        assert_eq!(
            client
                .provider_proxy_delay("", "HK-01", "https://www.gstatic.com/generate_204", 5_000)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            client
                .provider_proxy_delay("hk", "", "https://www.gstatic.com/generate_204", 5_000)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            client
                .provider_proxy_delay("hk", "HK-01", "ftp://example.com", 5_000)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            client
                .provider_proxy_delay("hk", "HK-01", "https://www.gstatic.com/generate_204", 0)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
    }
}
