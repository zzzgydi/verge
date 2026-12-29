//! Native Mihomo Proxy YAML and tested URI (`socks5://`, `vless://`, `ss://`)
//! importers for the independent node pool and `proxy-node` pipeline steps.

use std::net::{IpAddr, Ipv6Addr};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

use super::fingerprint::{
    compute_auto_name, extract_proxy_port, normalize_protocol, normalize_server,
};
use crate::{
    config::RESERVED_PIPELINE_KEYS,
    domain::{AppError, ErrorCode},
};

const MAX_PROXY_YAML_DEPTH: usize = 32;
const MAX_DISPLAY_NAME_LEN: usize = 128;

/// Built-in / system reserved names that cannot be assigned as a proxy display name.
const RESERVED_PROXY_NAMES: [&str; 7] = [
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "PASS",
    "COMPATIBLE",
    "Verge-Tailscale",
    "Verge-Tap",
];

/// A validated, normalized proxy entry parsed from a URI or Mihomo YAML snippet.
///
/// `proxy` does NOT hardcode a `"name"` key; callers should use
/// `effective_display_name()` (or store `suggested_name` as `display_name` in
/// `ManualNodeRecord`) so runtime `auto_name` fallback works cleanly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImportedProxy {
    pub suggested_name: Option<String>,
    pub proxy: serde_yaml::Mapping,
}

impl ImportedProxy {
    /// Returns the trimmed `suggested_name` if present, otherwise computes the
    /// runtime-only `PROTO · server:port` fallback display name.
    pub fn effective_display_name(&self) -> String {
        self.suggested_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| compute_auto_name(&self.proxy))
    }
}

/// Parse a single proxy share URI (`socks5://`, `vless://`, or `ss://`) into a
/// normalized Mihomo proxy mapping.
///
/// Rejects malformed URIs, missing host/port, `port=0`, unknown schemes, and
/// embedded `dialer-proxy` query parameters with `ErrorCode::ValidationFailed`.
pub fn parse_proxy_uri(uri: &str) -> Result<ImportedProxy, AppError> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err(validation_error("proxy URI must not be empty"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(validation_error(
            "proxy URI must not contain control characters or newlines",
        ));
    }

    let Some((scheme_raw, rest)) = trimmed.split_once("://") else {
        return Err(validation_error(
            "malformed proxy URI: missing '://' scheme delimiter",
        ));
    };
    if rest.is_empty() {
        return Err(validation_error("malformed proxy URI: empty body"));
    }

    match scheme_raw.to_ascii_lowercase().as_str() {
        "socks5" => parse_socks5_uri(trimmed),
        "vless" => parse_vless_uri(trimmed),
        "ss" => parse_ss_uri(rest),
        other => Err(validation_error(format!(
            "unsupported proxy URI scheme '{other}' (supported: socks5, vless, ss)"
        ))),
    }
}

/// Parse native Mihomo proxy YAML into one or more validated [`ImportedProxy`] entries.
///
/// Accepts:
/// - a single Mihomo proxy mapping (`type:`, `server:`, `port:`)
/// - a YAML sequence of proxy mappings (`- type: ...`)
/// - a mapping containing `{ proxies: [...] }`
///
/// Validates required fields (`type`, `server`, `port` in `1..=65535`) and strips
/// reserved controller keys.
pub fn parse_proxy_yaml(raw: &str) -> Result<Vec<ImportedProxy>, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Err(validation_error("proxy YAML must not be empty"));
    }

    let parsed: serde_yaml::Value = serde_yaml::from_str(cleaned)
        .map_err(|error| validation_error(format!("invalid proxy YAML: {error}")))?;

    match parsed {
        serde_yaml::Value::Sequence(items) => parse_proxy_sequence(items),
        serde_yaml::Value::Mapping(mut map) => {
            let proxies_key = yaml_key("proxies");
            let type_key = yaml_key("type");
            if map.contains_key(&proxies_key) && !map.contains_key(&type_key) {
                let Some(proxies_val) = map.remove(&proxies_key) else {
                    return Err(validation_error("proxy YAML 'proxies' field is missing"));
                };
                match proxies_val {
                    serde_yaml::Value::Sequence(items) => parse_proxy_sequence(items),
                    _ => Err(validation_error(
                        "proxy YAML 'proxies' field must be a sequence of proxy mappings",
                    )),
                }
            } else {
                Ok(vec![import_proxy_mapping(map)?])
            }
        }
        _ => Err(validation_error(
            "proxy YAML must be a proxy mapping, a sequence of proxy mappings, or { proxies: [...] }",
        )),
    }
}

fn parse_proxy_sequence(items: Vec<serde_yaml::Value>) -> Result<Vec<ImportedProxy>, AppError> {
    if items.is_empty() {
        return Err(validation_error("proxy YAML contains no proxy entries"));
    }
    let mut results = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let serde_yaml::Value::Mapping(map) = item else {
            return Err(validation_error(format!(
                "proxy YAML entry #{index} must be a mapping"
            )));
        };
        results.push(import_proxy_mapping(map).map_err(|error| {
            validation_error(format!("proxy YAML entry #{index}: {}", error.message))
        })?);
    }
    Ok(results)
}

fn import_proxy_mapping(mut map: serde_yaml::Mapping) -> Result<ImportedProxy, AppError> {
    let suggested_name = match map.remove(yaml_key("name")) {
        None | Some(serde_yaml::Value::Null) => None,
        Some(serde_yaml::Value::String(name)) => validate_optional_display_name(Some(&name))?,
        Some(_) => {
            return Err(validation_error("proxy 'name' must be a string"));
        }
    };
    let proxy = validate_and_normalize_proxy_mapping(map)?;
    Ok(ImportedProxy {
        suggested_name,
        proxy,
    })
}

/// Validate and normalize a Mihomo proxy mapping body (strips `"name"` and
/// reserved controller keys, validates JSON-safe structure and required
/// `type`/`server`/`port`).
pub(super) fn validate_and_normalize_proxy_mapping(
    mut map: serde_yaml::Mapping,
) -> Result<serde_yaml::Mapping, AppError> {
    validate_json_safe_mapping(&map, 0)?;

    // Strip reserved controller keys and any redundant embedded `name` key.
    map.remove(yaml_key("name"));
    for reserved in RESERVED_PIPELINE_KEYS {
        map.remove(yaml_key(reserved));
    }
    map.remove(yaml_key("external-controller-secret"));

    // Validate and normalize `type`.
    let raw_type = map
        .get(yaml_key("type"))
        .and_then(serde_yaml::Value::as_str)
        .ok_or_else(|| validation_error("proxy mapping requires a string 'type' field"))?;
    let proto = normalize_protocol(raw_type);
    if proto.is_empty()
        || !proto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(validation_error(format!(
            "invalid proxy 'type': '{raw_type}'"
        )));
    }
    map.insert(yaml_key("type"), serde_yaml::Value::String(proto));

    // Validate and normalize `server`.
    let raw_server = map
        .get(yaml_key("server"))
        .and_then(serde_yaml::Value::as_str)
        .ok_or_else(|| validation_error("proxy mapping requires a string 'server' field"))?;
    let server = validate_server_host(raw_server)?;
    map.insert(yaml_key("server"), serde_yaml::Value::String(server));

    // Validate and normalize `port` (strictly 1..=65535).
    let port = map
        .get(yaml_key("port"))
        .and_then(extract_proxy_port)
        .ok_or_else(|| {
            validation_error("proxy mapping requires an integer 'port' between 1 and 65535")
        })?;
    map.insert(yaml_key("port"), serde_yaml::Value::Number(port.into()));

    Ok(map)
}

pub(super) fn validate_optional_display_name(
    raw: Option<&str>,
) -> Result<Option<String>, AppError> {
    let Some(text) = raw else {
        return Ok(None);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_DISPLAY_NAME_LEN {
        return Err(validation_error(format!(
            "proxy display name exceeds {MAX_DISPLAY_NAME_LEN} bytes"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(validation_error(
            "proxy display name must not contain control characters",
        ));
    }
    if is_reserved_proxy_name(trimmed) {
        return Err(validation_error(format!(
            "proxy display name '{trimmed}' is reserved by Mihomo/Verge"
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

fn is_reserved_proxy_name(name: &str) -> bool {
    RESERVED_PROXY_NAMES
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

fn parse_socks5_uri(uri: &str) -> Result<ImportedProxy, AppError> {
    let parsed = url::Url::parse(uri)
        .map_err(|error| validation_error(format!("malformed socks5 URI: {error}")))?;
    if !parsed.path().is_empty() && parsed.path() != "/" {
        return Err(validation_error(
            "malformed socks5 URI: unexpected path component",
        ));
    }

    let raw_host = parsed
        .host_str()
        .ok_or_else(|| validation_error("socks5 URI is missing host"))?;
    let server = validate_server_host(raw_host)?;
    let port = parsed
        .port()
        .filter(|&p| p > 0)
        .ok_or_else(|| validation_error("socks5 URI requires a port between 1 and 65535"))?;

    let suggested_name = decode_optional_fragment(parsed.fragment())?;

    let mut proxy = serde_yaml::Mapping::new();
    proxy.insert(
        yaml_key("type"),
        serde_yaml::Value::String("socks5".to_owned()),
    );
    proxy.insert(yaml_key("server"), serde_yaml::Value::String(server));
    proxy.insert(yaml_key("port"), serde_yaml::Value::Number(port.into()));

    if !parsed.username().is_empty() {
        let username = percent_decode_utf8(parsed.username(), "socks5 username")?;
        proxy.insert(yaml_key("username"), serde_yaml::Value::String(username));
    }
    if let Some(raw_pass) = parsed.password() {
        let password = percent_decode_utf8(raw_pass, "socks5 password")?;
        proxy.insert(yaml_key("password"), serde_yaml::Value::String(password));
    }

    if let Some(query) = parsed.query() {
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let lower_key = key.to_ascii_lowercase();
            reject_forbidden_query_key(&lower_key)?;
            match lower_key.as_str() {
                "udp" => {
                    let flag = parse_bool_param("udp", &value)?;
                    proxy.insert(yaml_key("udp"), serde_yaml::Value::Bool(flag));
                }
                "tls" => {
                    let flag = parse_bool_param("tls", &value)?;
                    proxy.insert(yaml_key("tls"), serde_yaml::Value::Bool(flag));
                }
                "skip-cert-verify" | "skip_cert_verify" | "insecure" | "allowinsecure" => {
                    let flag = parse_bool_param(&key, &value)?;
                    proxy.insert(yaml_key("skip-cert-verify"), serde_yaml::Value::Bool(flag));
                }
                "fp" | "fingerprint" if !value.is_empty() => {
                    proxy.insert(
                        yaml_key("fingerprint"),
                        serde_yaml::Value::String(value.into_owned()),
                    );
                }
                _ => {}
            }
        }
    }

    Ok(ImportedProxy {
        suggested_name,
        proxy,
    })
}

fn parse_vless_uri(uri: &str) -> Result<ImportedProxy, AppError> {
    let parsed = url::Url::parse(uri)
        .map_err(|error| validation_error(format!("malformed vless URI: {error}")))?;
    if !parsed.path().is_empty() && parsed.path() != "/" {
        return Err(validation_error(
            "malformed vless URI: unexpected path component",
        ));
    }
    if parsed.password().is_some() {
        return Err(validation_error(
            "malformed vless URI: userinfo must contain only UUID without ':password'",
        ));
    }

    let uuid = percent_decode_utf8(parsed.username(), "vless uuid")?;
    let uuid = uuid.trim().to_owned();
    if uuid.is_empty() || uuid.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(validation_error("vless URI requires a valid UUID"));
    }

    let raw_host = parsed
        .host_str()
        .ok_or_else(|| validation_error("vless URI is missing host"))?;
    let server = validate_server_host(raw_host)?;
    let port = parsed
        .port()
        .filter(|&p| p > 0)
        .ok_or_else(|| validation_error("vless URI requires a port between 1 and 65535"))?;

    let suggested_name = decode_optional_fragment(parsed.fragment())?;

    let mut security: Option<String> = None;
    let mut sni: Option<String> = None;
    let mut fp: Option<String> = None;
    let mut pbk: Option<String> = None;
    let mut sid: Option<String> = None;
    let mut flow: Option<String> = None;
    let mut transport: Option<String> = None;
    let mut path: Option<String> = None;
    let mut host_header: Option<String> = None;
    let mut service_name: Option<String> = None;
    let mut alpn: Option<Vec<String>> = None;
    let mut skip_cert_verify: Option<bool> = None;
    let mut udp: Option<bool> = None;
    let mut encryption: Option<String> = None;

    if let Some(query) = parsed.query() {
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let lower_key = key.to_ascii_lowercase();
            reject_forbidden_query_key(&lower_key)?;
            let val = value.into_owned();
            match lower_key.as_str() {
                "security" => {
                    if !val.is_empty() {
                        security = Some(val.to_ascii_lowercase());
                    }
                }
                "sni" | "servername" | "server-name" => {
                    if !val.is_empty() {
                        sni = Some(val);
                    }
                }
                "fp" | "client-fingerprint" | "fingerprint" => {
                    if !val.is_empty() {
                        fp = Some(val);
                    }
                }
                "pbk" | "public-key" => {
                    if !val.is_empty() {
                        pbk = Some(val);
                    }
                }
                "sid" | "short-id" => {
                    if !val.is_empty() {
                        sid = Some(val);
                    }
                }
                "flow" => {
                    if !val.is_empty() {
                        flow = Some(val);
                    }
                }
                "type" | "network" => {
                    if !val.is_empty() {
                        transport = Some(val.to_ascii_lowercase());
                    }
                }
                "path" => {
                    if !val.is_empty() {
                        path = Some(val);
                    }
                }
                "host" => {
                    if !val.is_empty() {
                        host_header = Some(val);
                    }
                }
                "servicename" | "service-name" => {
                    if !val.is_empty() {
                        service_name = Some(val);
                    }
                }
                "alpn" => {
                    let entries: Vec<String> = val
                        .split(',')
                        .map(str::trim)
                        .filter(|item| !item.is_empty())
                        .map(str::to_owned)
                        .collect();
                    if !entries.is_empty() {
                        alpn = Some(entries);
                    }
                }
                "skip-cert-verify" | "skip_cert_verify" | "insecure" | "allowinsecure" => {
                    skip_cert_verify = Some(parse_bool_param(&key, &val)?);
                }
                "udp" => {
                    udp = Some(parse_bool_param("udp", &val)?);
                }
                "encryption" if !val.is_empty() && !val.eq_ignore_ascii_case("none") => {
                    encryption = Some(val);
                }
                _ => {}
            }
        }
    }

    let mut proxy = serde_yaml::Mapping::new();
    proxy.insert(
        yaml_key("type"),
        serde_yaml::Value::String("vless".to_owned()),
    );
    proxy.insert(yaml_key("server"), serde_yaml::Value::String(server));
    proxy.insert(yaml_key("port"), serde_yaml::Value::Number(port.into()));
    proxy.insert(yaml_key("uuid"), serde_yaml::Value::String(uuid));

    if let Some(enc) = encryption {
        proxy.insert(yaml_key("encryption"), serde_yaml::Value::String(enc));
    }
    if let Some(flag) = udp {
        proxy.insert(yaml_key("udp"), serde_yaml::Value::Bool(flag));
    }
    if let Some(flow_val) = flow {
        proxy.insert(yaml_key("flow"), serde_yaml::Value::String(flow_val));
    }

    match security.as_deref() {
        None | Some("none") => {}
        Some("tls") => {
            proxy.insert(yaml_key("tls"), serde_yaml::Value::Bool(true));
        }
        Some("reality") => {
            let public_key = pbk.ok_or_else(|| {
                validation_error("vless reality URI requires a non-empty 'pbk' (public-key) param")
            })?;
            proxy.insert(yaml_key("tls"), serde_yaml::Value::Bool(true));
            let mut reality_opts = serde_yaml::Mapping::new();
            reality_opts.insert(
                yaml_key("public-key"),
                serde_yaml::Value::String(public_key),
            );
            if let Some(short_id) = sid {
                reality_opts.insert(yaml_key("short-id"), serde_yaml::Value::String(short_id));
            }
            proxy.insert(
                yaml_key("reality-opts"),
                serde_yaml::Value::Mapping(reality_opts),
            );
        }
        Some(other) => {
            return Err(validation_error(format!(
                "unsupported vless security '{other}' (supported: none, tls, reality)"
            )));
        }
    }

    if let Some(servername) = sni {
        proxy.insert(
            yaml_key("servername"),
            serde_yaml::Value::String(servername),
        );
    }
    if let Some(fingerprint) = fp {
        proxy.insert(
            yaml_key("client-fingerprint"),
            serde_yaml::Value::String(fingerprint),
        );
    }
    if let Some(entries) = alpn {
        proxy.insert(
            yaml_key("alpn"),
            serde_yaml::Value::Sequence(
                entries.into_iter().map(serde_yaml::Value::String).collect(),
            ),
        );
    }
    if let Some(flag) = skip_cert_verify {
        proxy.insert(yaml_key("skip-cert-verify"), serde_yaml::Value::Bool(flag));
    }

    match transport.as_deref() {
        None => {}
        Some("tcp" | "raw") => {
            proxy.insert(
                yaml_key("network"),
                serde_yaml::Value::String("tcp".to_owned()),
            );
        }
        Some("ws") => {
            proxy.insert(
                yaml_key("network"),
                serde_yaml::Value::String("ws".to_owned()),
            );
            let mut ws_opts = serde_yaml::Mapping::new();
            if let Some(ws_path) = path {
                ws_opts.insert(yaml_key("path"), serde_yaml::Value::String(ws_path));
            }
            if let Some(ws_host) = host_header {
                let mut headers = serde_yaml::Mapping::new();
                headers.insert(yaml_key("Host"), serde_yaml::Value::String(ws_host));
                ws_opts.insert(yaml_key("headers"), serde_yaml::Value::Mapping(headers));
            }
            if !ws_opts.is_empty() {
                proxy.insert(yaml_key("ws-opts"), serde_yaml::Value::Mapping(ws_opts));
            }
        }
        Some("grpc") => {
            proxy.insert(
                yaml_key("network"),
                serde_yaml::Value::String("grpc".to_owned()),
            );
            if let Some(svc) = service_name {
                let mut grpc_opts = serde_yaml::Mapping::new();
                grpc_opts.insert(
                    yaml_key("grpc-service-name"),
                    serde_yaml::Value::String(svc),
                );
                proxy.insert(yaml_key("grpc-opts"), serde_yaml::Value::Mapping(grpc_opts));
            }
        }
        Some("h2") => {
            proxy.insert(
                yaml_key("network"),
                serde_yaml::Value::String("h2".to_owned()),
            );
            let mut h2_opts = serde_yaml::Mapping::new();
            if let Some(h2_path) = path {
                h2_opts.insert(yaml_key("path"), serde_yaml::Value::String(h2_path));
            }
            if let Some(h2_host) = host_header {
                h2_opts.insert(
                    yaml_key("host"),
                    serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(h2_host)]),
                );
            }
            if !h2_opts.is_empty() {
                proxy.insert(yaml_key("h2-opts"), serde_yaml::Value::Mapping(h2_opts));
            }
        }
        Some("http") => {
            proxy.insert(
                yaml_key("network"),
                serde_yaml::Value::String("http".to_owned()),
            );
            let mut http_opts = serde_yaml::Mapping::new();
            if let Some(http_path) = path {
                http_opts.insert(
                    yaml_key("path"),
                    serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(http_path)]),
                );
            }
            if let Some(http_host) = host_header {
                let mut headers = serde_yaml::Mapping::new();
                headers.insert(
                    yaml_key("Host"),
                    serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(http_host)]),
                );
                http_opts.insert(yaml_key("headers"), serde_yaml::Value::Mapping(headers));
            }
            if !http_opts.is_empty() {
                proxy.insert(yaml_key("http-opts"), serde_yaml::Value::Mapping(http_opts));
            }
        }
        Some(other) => {
            return Err(validation_error(format!(
                "unsupported vless transport type '{other}' (supported: tcp, ws, grpc, h2, http)"
            )));
        }
    }

    Ok(ImportedProxy {
        suggested_name,
        proxy,
    })
}

fn parse_ss_uri(rest: &str) -> Result<ImportedProxy, AppError> {
    let (before_frag, raw_frag) = match rest.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (rest, None),
    };
    let suggested_name = decode_optional_fragment(raw_frag)?;

    let (authority_and_path, raw_query) = match before_frag.split_once('?') {
        Some((before, query)) => (before, Some(query)),
        None => (before_frag, None),
    };

    let mut udp: Option<bool> = None;
    if let Some(query) = raw_query {
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            let lower_key = key.to_ascii_lowercase();
            reject_forbidden_query_key(&lower_key)?;
            if lower_key == "udp" {
                udp = Some(parse_bool_param("udp", &value)?);
            } else if lower_key == "plugin" {
                return Err(validation_error(
                    "ss:// URIs with '?plugin=...' are not supported by the URI importer; import this node as Mihomo YAML with explicit 'plugin' and 'plugin-opts' fields instead",
                ));
            }
        }
    }

    let authority = authority_and_path
        .strip_suffix('/')
        .unwrap_or(authority_and_path);
    if authority.is_empty() {
        return Err(validation_error("malformed ss URI: empty authority"));
    }

    let (cipher, password, server, port) =
        if let Some((userinfo_raw, host_port_raw)) = authority.rsplit_once('@') {
            // SIP002: either `base64(method:password)@host:port` or plain `method:password@host:port`.
            let (server, port) = parse_host_port(host_port_raw, "ss")?;
            let (cipher, password) =
                if let Some((raw_method, raw_pass)) = userinfo_raw.split_once(':') {
                    let method = percent_decode_utf8(raw_method, "ss cipher")?;
                    let pass = percent_decode_utf8(raw_pass, "ss password")?;
                    (method, pass)
                } else {
                    let decoded_userinfo = if userinfo_raw.contains('%') {
                        percent_decode_utf8(userinfo_raw, "ss userinfo")?
                    } else {
                        userinfo_raw.to_owned()
                    };
                    let decoded = decode_base64_utf8(&decoded_userinfo, "ss userinfo")?;
                    let Some((method, pass)) = decoded.split_once(':') else {
                        return Err(validation_error(
                            "malformed ss URI: decoded userinfo must be 'method:password'",
                        ));
                    };
                    (method.to_owned(), pass.to_owned())
                };
            (cipher, password, server, port)
        } else {
            // Legacy full-base64: `ss://base64(method:password@host:port)#name`.
            let decoded = decode_base64_utf8(authority, "legacy ss payload")?;
            let Some((creds, host_port_raw)) = decoded.rsplit_once('@') else {
                return Err(validation_error(
                    "malformed legacy ss URI: decoded payload missing '@' separator",
                ));
            };
            let Some((method, pass)) = creds.split_once(':') else {
                return Err(validation_error(
                    "malformed legacy ss URI: credentials must be 'method:password'",
                ));
            };
            let (server, port) = parse_host_port(host_port_raw, "ss")?;
            (method.to_owned(), pass.to_owned(), server, port)
        };

    let cipher = cipher.trim().to_owned();
    if cipher.is_empty()
        || !cipher
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(validation_error(format!("invalid ss cipher '{cipher}'")));
    }
    if password.is_empty() || password.chars().any(char::is_control) {
        return Err(validation_error("ss URI requires a non-empty password"));
    }

    let mut proxy = serde_yaml::Mapping::new();
    proxy.insert(yaml_key("type"), serde_yaml::Value::String("ss".to_owned()));
    proxy.insert(yaml_key("server"), serde_yaml::Value::String(server));
    proxy.insert(yaml_key("port"), serde_yaml::Value::Number(port.into()));
    proxy.insert(yaml_key("cipher"), serde_yaml::Value::String(cipher));
    proxy.insert(yaml_key("password"), serde_yaml::Value::String(password));
    if let Some(flag) = udp {
        proxy.insert(yaml_key("udp"), serde_yaml::Value::Bool(flag));
    }

    Ok(ImportedProxy {
        suggested_name,
        proxy,
    })
}

fn parse_host_port(raw: &str, scheme: &str) -> Result<(String, u16), AppError> {
    if raw.is_empty()
        || raw.contains('/')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(validation_error(format!(
            "malformed {scheme} URI host:port '{raw}'"
        )));
    }

    let (host, port_str) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((ipv6_raw, after_bracket)) = rest.split_once(']') else {
            return Err(validation_error(format!(
                "malformed {scheme} URI: unclosed IPv6 bracket in '{raw}'"
            )));
        };
        let Some(port_part) = after_bracket.strip_prefix(':') else {
            return Err(validation_error(format!(
                "malformed {scheme} URI: missing ':port' after IPv6 address in '{raw}'"
            )));
        };
        let ipv6: Ipv6Addr = ipv6_raw.parse().map_err(|_| {
            validation_error(format!(
                "malformed {scheme} URI: invalid IPv6 host '{ipv6_raw}'"
            ))
        })?;
        (ipv6.to_string(), port_part)
    } else {
        let Some((host_raw, port_part)) = raw.split_once(':') else {
            return Err(validation_error(format!(
                "malformed {scheme} URI: missing ':port' in '{raw}'"
            )));
        };
        if port_part.contains(':') {
            return Err(validation_error(format!(
                "malformed {scheme} URI: IPv6 host must be enclosed in brackets in '{raw}'"
            )));
        }
        (validate_server_host(host_raw)?, port_part)
    };

    let port = port_str
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| {
            validation_error(format!(
                "malformed {scheme} URI: port must be between 1 and 65535 (got '{port_str}')"
            ))
        })?;

    Ok((host, port))
}

fn validate_server_host(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(validation_error("proxy 'server' must be a non-empty host"));
    }

    if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        let ipv6: Ipv6Addr = inner
            .parse()
            .map_err(|_| validation_error(format!("invalid bracketed IPv6 server '{trimmed}'")))?;
        return Ok(ipv6.to_string());
    }

    if trimmed.contains('[') || trimmed.contains(']') || trimmed.contains('/') {
        return Err(validation_error(format!(
            "invalid proxy 'server' host '{trimmed}'"
        )));
    }

    if trimmed.contains(':') {
        let ipv6: Ipv6Addr = trimmed
            .parse()
            .map_err(|_| validation_error(format!("invalid IPv6 proxy 'server' '{trimmed}'")))?;
        return Ok(ipv6.to_string());
    }

    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }

    let normalized = normalize_server(trimmed);
    if normalized.is_empty() {
        return Err(validation_error("proxy 'server' must be a non-empty host"));
    }
    Ok(normalized)
}

fn decode_base64_utf8(input: &str, context: &str) -> Result<String, AppError> {
    if input.is_empty() || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(validation_error(format!("invalid base64 in {context}")));
    }
    let bytes = STANDARD
        .decode(input)
        .or_else(|_| STANDARD_NO_PAD.decode(input))
        .or_else(|_| URL_SAFE.decode(input))
        .or_else(|_| URL_SAFE_NO_PAD.decode(input))
        .map_err(|_| validation_error(format!("invalid base64 in {context}")))?;
    String::from_utf8(bytes)
        .map_err(|_| validation_error(format!("decoded {context} is not valid UTF-8")))
}

fn percent_decode_utf8(raw: &str, context: &str) -> Result<String, AppError> {
    percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .map(std::borrow::Cow::into_owned)
        .map_err(|_| validation_error(format!("invalid UTF-8 percent-encoding in {context}")))
}

fn decode_optional_fragment(raw_frag: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(frag) = raw_frag else {
        return Ok(None);
    };
    let decoded = percent_decode_utf8(frag, "URI fragment")?;
    validate_optional_display_name(Some(&decoded))
}

fn reject_forbidden_query_key(lower_key: &str) -> Result<(), AppError> {
    if matches!(lower_key, "dialer-proxy" | "dialer_proxy") {
        return Err(validation_error(
            "embedded 'dialer-proxy' is not allowed in proxy URIs; configure chaining in pipeline.yaml instead",
        ));
    }
    Ok(())
}

fn parse_bool_param(name: &str, value: &str) -> Result<bool, AppError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(validation_error(format!(
            "invalid boolean value '{other}' for URI parameter '{name}'"
        ))),
    }
}

fn validate_json_safe_mapping(map: &serde_yaml::Mapping, depth: usize) -> Result<(), AppError> {
    if depth > MAX_PROXY_YAML_DEPTH {
        return Err(validation_error(format!(
            "proxy mapping nesting exceeds {MAX_PROXY_YAML_DEPTH} levels"
        )));
    }
    for (key, value) in map {
        if key.as_str().is_none() {
            return Err(validation_error(
                "proxy mapping keys must be plain YAML strings",
            ));
        }
        validate_json_safe_value(value, depth + 1)?;
    }
    Ok(())
}

fn validate_json_safe_value(value: &serde_yaml::Value, depth: usize) -> Result<(), AppError> {
    if depth > MAX_PROXY_YAML_DEPTH {
        return Err(validation_error(format!(
            "proxy mapping nesting exceeds {MAX_PROXY_YAML_DEPTH} levels"
        )));
    }
    match value {
        serde_yaml::Value::Null | serde_yaml::Value::Bool(_) | serde_yaml::Value::String(_) => {
            Ok(())
        }
        serde_yaml::Value::Number(num) => {
            if num.as_u64().is_some() || num.as_i64().is_some() {
                return Ok(());
            }
            if num.as_f64().is_some_and(f64::is_finite) {
                return Ok(());
            }
            Err(validation_error(
                "proxy mapping numbers must be finite JSON-compatible values",
            ))
        }
        serde_yaml::Value::Sequence(items) => {
            for item in items {
                validate_json_safe_value(item, depth + 1)?;
            }
            Ok(())
        }
        serde_yaml::Value::Mapping(map) => validate_json_safe_mapping(map, depth + 1),
        serde_yaml::Value::Tagged(_) => Err(validation_error(
            "tagged YAML values are not supported in proxy definitions",
        )),
    }
}

fn yaml_key(key: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(key.to_owned())
}

fn validation_error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::ValidationFailed, message)
}
