use std::{
    io::Read as _,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use http::HeaderMap;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use url::{Host, Url};

use crate::domain::{AppError, ErrorCode};

pub const CIMD_MAX_BODY_BYTES: usize = 64 * 1024;
pub const CIMD_TIMEOUT: Duration = Duration::from_secs(5);
pub const CIMD_MAX_CONCURRENT_FETCHES: usize = 4;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CimdClientMetadata {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawCimdDocument {
    client_id: String,
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

pub fn validate_host_header(headers: &HeaderMap) -> Result<(), &'static str> {
    let mut values = headers.get_all(http::header::HOST).iter();
    let Some(first) = values.next() else {
        return Err("Forbidden: missing Host header");
    };
    if values.next().is_some() {
        return Err("Forbidden: duplicate Host header");
    }
    let raw = first
        .to_str()
        .map_err(|_| "Forbidden: invalid Host header")?
        .trim();
    if raw.is_empty() {
        return Err("Forbidden: empty Host header");
    }
    let host = extract_authority_host(raw).ok_or("Forbidden: malformed Host header")?;
    if is_loopback_hostname(&host) {
        Ok(())
    } else {
        Err("Forbidden: Host header is not a loopback address")
    }
}

pub fn validate_origin_header(headers: &HeaderMap) -> Result<(), &'static str> {
    let mut values = headers.get_all(http::header::ORIGIN).iter();
    let Some(first) = values.next() else {
        return Ok(());
    };
    if values.next().is_some() {
        return Err("Forbidden: duplicate Origin header");
    }
    let raw = first
        .to_str()
        .map_err(|_| "Forbidden: invalid Origin header")?
        .trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return Err("Forbidden: Origin header is not allowed");
    }
    let parsed = Url::parse(raw).map_err(|_| "Forbidden: malformed Origin header")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Forbidden: Origin scheme is not allowed");
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || (parsed.path() != "/" && !parsed.path().is_empty())
    {
        return Err("Forbidden: malformed Origin header");
    }
    let Some(host) = parsed.host_str() else {
        return Err("Forbidden: Origin missing host");
    };
    if is_loopback_hostname(host) {
        Ok(())
    } else {
        Err("Forbidden: Origin header is not a loopback origin")
    }
}

pub fn extract_trusted_loopback_origin(headers: &HeaderMap) -> Option<String> {
    if validate_origin_header(headers).is_err() {
        return None;
    }
    headers
        .get(http::header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub fn extract_authority_host(authority: &str) -> Option<String> {
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        let host = &authority[1..end];
        let rest = &authority[end + 1..];
        if !rest.is_empty() {
            let port_str = rest.strip_prefix(':')?;
            if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        return Some(host.to_ascii_lowercase());
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if host.contains(':')
            || port_str.is_empty()
            || !port_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        return Some(host.to_ascii_lowercase());
    }
    Some(authority.to_ascii_lowercase())
}

pub fn is_loopback_hostname(host: &str) -> bool {
    let trimmed = host.trim_matches(['[', ']']);
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

pub fn constant_time_eq(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

pub fn generate_random_token(prefix: &str, num_bytes: usize) -> Result<String, AppError> {
    let mut bytes = vec![0u8; num_bytes];
    getrandom::fill(&mut bytes)
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
    Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

pub fn pkce_s256_challenge(code_verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()))
}

pub fn verify_pkce_s256(code_verifier: &str, expected_challenge: &str) -> bool {
    if !(43..=128).contains(&code_verifier.len()) {
        return false;
    }
    if !code_verifier
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
    {
        return false;
    }
    let computed = pkce_s256_challenge(code_verifier);
    constant_time_eq(&computed, expected_challenge)
}

pub fn validate_redirect_uri(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed != raw
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(
            "redirect_uri must not be empty or contain whitespace/control characters".into(),
        );
    }
    let parsed = Url::parse(trimmed).map_err(|error| format!("invalid redirect_uri: {error}"))?;
    if parsed.fragment().is_some() {
        return Err("redirect_uri must not contain a URI fragment".into());
    }
    match parsed.scheme() {
        "http" => {
            let host = parsed
                .host_str()
                .ok_or_else(|| "http redirect_uri must have a host".to_owned())?;
            if is_loopback_hostname(host) {
                Ok(parsed)
            } else {
                Err("http redirect_uri is restricted to loopback hosts (127.0.0.1, localhost, [::1])".into())
            }
        }
        "https" => Err(
            "public https redirect_uris are not permitted; use loopback http or a custom app scheme"
                .into(),
        ),
        "javascript" | "data" | "file" | "vbscript" | "blob" | "about" | "ws" | "wss" => Err(
            format!("redirect_uri scheme '{}' is not permitted", parsed.scheme()),
        ),
        scheme => {
            let valid_scheme = scheme
                .bytes()
                .next()
                .is_some_and(|first| first.is_ascii_lowercase())
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'+' | b'-' | b'.'));
            if valid_scheme {
                Ok(parsed)
            } else {
                Err(format!("invalid custom redirect_uri scheme '{scheme}'"))
            }
        }
    }
}

pub fn redirect_uri_matches(registered: &str, requested: &str) -> bool {
    let (Ok(reg_url), Ok(req_url)) = (
        validate_redirect_uri(registered),
        validate_redirect_uri(requested),
    ) else {
        return false;
    };
    if reg_url == req_url {
        return true;
    }
    // RFC 8252 Section 7.3: loopback redirect URIs allow dynamic ports.
    if reg_url.scheme() == "http"
        && req_url.scheme() == "http"
        && reg_url.host_str().is_some_and(is_loopback_hostname)
        && req_url.host_str().is_some_and(is_loopback_hostname)
    {
        let same_host = reg_url
            .host_str()
            .zip(req_url.host_str())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
        return same_host && reg_url.path() == req_url.path() && reg_url.query() == req_url.query();
    }
    false
}

pub fn validate_resource_param(
    resource: Option<&str>,
    bound_port: u16,
) -> Result<Option<String>, String> {
    let Some(raw) = resource.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let parsed = Url::parse(raw).map_err(|_| "invalid resource URI".to_owned())?;
    if parsed.scheme() != "http"
        || parsed.port_or_known_default() != Some(bound_port)
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/mcp"
    {
        return Err("resource URI does not match this Verge MCP endpoint".into());
    }
    let Some(host) = parsed.host_str() else {
        return Err("resource URI missing host".into());
    };
    if !is_loopback_hostname(host) {
        return Err("resource URI must target local loopback".into());
    }
    Ok(Some(canonical_resource_uri(bound_port)))
}

pub fn canonical_resource_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

pub fn canonical_issuer_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

pub fn is_cimd_client_id(client_id: &str) -> bool {
    client_id.starts_with("https://")
}

pub fn validate_cimd_client_id_url(client_id: &str) -> Result<Url, String> {
    let parsed =
        Url::parse(client_id).map_err(|error| format!("invalid CIMD client_id URL: {error}"))?;
    if parsed.scheme() != "https" {
        return Err("CIMD client_id must use https://".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return Err("CIMD client_id must not contain credentials or fragments".into());
    }
    if parsed.path().is_empty() || parsed.path() == "/" {
        return Err("CIMD client_id URL must include a non-root metadata path".into());
    }
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower.ends_with(".home.arpa")
                || !lower.contains('.')
            {
                return Err("CIMD client_id host must be a public domain name".into());
            }
            Ok(parsed)
        }
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => {
            Err("CIMD client_id must not use raw IP addresses".into())
        }
        None => Err("CIMD client_id URL missing host".into()),
    }
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

pub fn validate_mcp_public_http_url(
    raw: &str,
    require_https: bool,
    label: &str,
) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{label} must be a valid single-line URL without whitespace or control characters"),
        ));
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("{label} must be a valid URL"),
        )
    })?;
    let scheme_ok = if require_https {
        parsed.scheme() == "https"
    } else {
        matches!(parsed.scheme(), "http" | "https")
    };
    if !scheme_ok {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            if require_https {
                format!("{label} must use https://")
            } else {
                format!("{label} must use http:// or https://")
            },
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{label} must not embed username or password credentials"),
        ));
    }
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower.ends_with(".home.arpa")
                || !lower.contains('.')
            {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{label} host must be a public domain name or public IP"),
                ));
            }
        }
        Some(Host::Ipv4(v4)) => {
            if !is_public_ipv4(v4) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{label} must not target loopback, private, or reserved IP addresses"),
                ));
            }
        }
        Some(Host::Ipv6(v6)) => {
            if !is_public_ipv6(v6) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{label} must not target loopback, private, or reserved IP addresses"),
                ));
            }
        }
        None => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("{label} must include a host"),
            ));
        }
    }
    Ok(trimmed.to_owned())
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
    let is_benchmark = octets[0] == 198 && matches!(octets[1], 18 | 19);
    let is_reserved = octets[0] >= 240;
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
        || is_benchmark
        || is_reserved)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let seg0 = ip.segments()[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || is_ula || is_link_local)
}

pub fn validate_cimd_document(
    expected_client_id: &str,
    requested_redirect_uri: &str,
    body: &[u8],
) -> Result<CimdClientMetadata, String> {
    if body.len() > CIMD_MAX_BODY_BYTES {
        return Err("CIMD metadata document exceeds 64 KiB limit".into());
    }
    let doc: RawCimdDocument = serde_json::from_slice(body)
        .map_err(|error| format!("invalid CIMD metadata JSON: {error}"))?;
    if doc.client_id != expected_client_id {
        return Err("CIMD metadata client_id does not match requested client_id".into());
    }
    if doc.redirect_uris.is_empty() {
        return Err("CIMD metadata document must declare at least one redirect_uri".into());
    }
    for uri in &doc.redirect_uris {
        validate_redirect_uri(uri)?;
    }
    if !doc
        .redirect_uris
        .iter()
        .any(|uri| redirect_uri_matches(uri, requested_redirect_uri))
    {
        return Err("requested redirect_uri is not registered in CIMD metadata".into());
    }
    let client_name = doc
        .client_name
        .map(|name| sanitize_client_name(&name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            Url::parse(expected_client_id)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_else(|| "MCP Client".into())
        });
    Ok(CimdClientMetadata {
        client_id: doc.client_id,
        client_name,
        redirect_uris: doc.redirect_uris,
    })
}

pub fn fetch_cimd_document(
    client_id: &str,
    requested_redirect_uri: &str,
) -> Result<CimdClientMetadata, String> {
    let url = validate_cimd_client_id_url(client_id)?;
    let host = url
        .host_str()
        .ok_or_else(|| "CIMD URL missing host".to_owned())?;
    let port = url.port_or_known_default().unwrap_or(443);
    let resolved: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("failed to resolve CIMD host: {error}"))?
        .collect();
    if resolved.is_empty() {
        return Err("CIMD host resolved to no addresses".into());
    }
    if resolved.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err("CIMD host resolved to a private or non-public IP address".into());
    }
    let mut builder = reqwest::blocking::Client::builder()
        .no_proxy()
        .connect_timeout(CIMD_TIMEOUT)
        .timeout(CIMD_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("Verge-MCP/{}", env!("CARGO_PKG_VERSION")));
    builder = builder.resolve_to_addrs(host, &resolved);
    let client = builder
        .build()
        .map_err(|error| format!("failed to build CIMD HTTP client: {error}"))?;
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .map_err(|error| format!("failed to fetch CIMD metadata: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "CIMD metadata endpoint returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut limited = response.take((CIMD_MAX_BODY_BYTES + 1) as u64);
    let mut body = Vec::new();
    limited
        .read_to_end(&mut body)
        .map_err(|error| format!("failed to read CIMD metadata body: {error}"))?;
    validate_cimd_document(client_id, requested_redirect_uri, &body)
}

pub fn sanitize_client_name(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect()
}

pub fn html_escape(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}
