//! Canonical proxy content fingerprinting, advisory endpoint grouping keys, and
//! runtime-only fallback display names (`auto_name`).

use std::net::IpAddr;

use sha2::{Digest, Sha256};

const FINGERPRINT_DOMAIN_PREFIX: &[u8] = b"verge-proxy-content-fp:v1\0";

/// Top-level proxy keys that describe display naming or local routing topology
/// rather than the proxy endpoint and credentials themselves.
const NON_IDENTITY_PROXY_KEYS: [&str; 3] = ["name", "interface-name", "routing-mark"];

/// Compute a deterministic `sha256:<64-hex>` content fingerprint for a Mihomo
/// proxy mapping.
///
/// - Strips non-identity display/topology keys: `name`, `dialer-proxy`,
///   `interface-name`, and `routing-mark`.
/// - Canonicalizes map key ordering recursively.
/// - Normalizes `type` (lowercase), `server` (stripped IPv6 brackets / lowercase
///   hostname or canonical RFC 5952 IP representation), and `port` (canonical
///   integer representation).
/// - Preserves ordered arrays and exact credential bytes (`password`, `uuid`,
///   `username`, `private-key`, `cipher`, `sni`, `servername`, `tls`,
///   `reality-opts`, `ws-opts`, `grpc-opts`, `headers`, etc.).
/// - Never exposes plaintext credentials in the returned digest.
pub fn compute_proxy_content_fingerprint(proxy: &serde_yaml::Mapping) -> String {
    let mut canonical_entries: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(proxy.len());

    for (raw_key, raw_value) in proxy {
        let key_str = yaml_str(raw_key);
        if key_str
            .is_some_and(|key| NON_IDENTITY_PROXY_KEYS.contains(&key) || super::is_dialer_key(key))
        {
            continue;
        }

        let mut encoded_key = Vec::new();
        encode_canonical_value(&mut encoded_key, raw_key);

        let mut encoded_val = Vec::new();
        match key_str {
            Some("type") => {
                if let Some(proto) = yaml_str(raw_value).map(normalize_protocol) {
                    encode_string(&mut encoded_val, &proto);
                } else {
                    encode_canonical_value(&mut encoded_val, raw_value);
                }
            }
            Some("server") => {
                if let Some(server) = yaml_str(raw_value).map(normalize_server) {
                    encode_string(&mut encoded_val, &server);
                } else {
                    encode_canonical_value(&mut encoded_val, raw_value);
                }
            }
            Some("port") => {
                if let Some(port) = extract_proxy_port(raw_value) {
                    encode_u64(&mut encoded_val, u64::from(port));
                } else {
                    encode_canonical_value(&mut encoded_val, raw_value);
                }
            }
            _ => encode_canonical_value(&mut encoded_val, raw_value),
        }

        canonical_entries.push((encoded_key, encoded_val));
    }

    canonical_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    hasher.update(FINGERPRINT_DOMAIN_PREFIX);
    hasher.update(b"M");
    hasher.update((canonical_entries.len() as u64).to_be_bytes());
    for (encoded_key, encoded_val) in canonical_entries {
        hasher.update(encoded_key);
        hasher.update(encoded_val);
    }

    format!("sha256:{}", hex::encode(hasher.finalize()))
}

/// Compute an advisory `(protocol, server, port)` grouping key for a Mihomo
/// proxy mapping, returning `None` if any endpoint component is missing or invalid.
pub fn compute_endpoint_fingerprint(proxy: &serde_yaml::Mapping) -> Option<String> {
    let protocol = extract_proxy_protocol(proxy)?;
    let server = extract_proxy_server(proxy)?;
    let port = proxy
        .get(serde_yaml::Value::String("port".to_owned()))
        .and_then(extract_proxy_port)?;

    Some(format!(
        "{protocol}:{}:{port}",
        format_host_for_port(&server)
    ))
}

/// Compute a runtime-only human-readable fallback display name for a proxy mapping
/// (`PROTO · server:port`, e.g. `SOCKS5 · 104.28.41.91:1080`,
/// `VLESS · jp.example.com:443`, `SS · 1.2.3.4:8388`).
///
/// This value is strictly computed on demand and must NEVER be persisted to
/// `profiles/nodes.json`.
pub fn compute_auto_name(proxy: &serde_yaml::Mapping) -> String {
    let proto = extract_proxy_protocol(proxy)
        .map(|p| p.to_ascii_uppercase())
        .unwrap_or_else(|| "PROXY".to_owned());
    let server = extract_proxy_server(proxy);
    let port = proxy
        .get(serde_yaml::Value::String("port".to_owned()))
        .and_then(extract_proxy_port);

    match (server, port) {
        (Some(host), Some(port)) => format!("{proto} · {}:{port}", format_host_for_port(&host)),
        (Some(host), None) => format!("{proto} · {}", format_host_for_port(&host)),
        (None, _) => proto,
    }
}

pub(super) fn normalize_protocol(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub(super) fn normalize_server(raw: &str) -> String {
    let trimmed = raw.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    if let Ok(ip) = unbracketed.parse::<IpAddr>() {
        ip.to_string()
    } else {
        unbracketed.to_ascii_lowercase()
    }
}

pub(super) fn extract_proxy_port(value: &serde_yaml::Value) -> Option<u16> {
    match unwrap_tagged(value) {
        serde_yaml::Value::Number(num) => {
            if let Some(u) = num.as_u64() {
                u16::try_from(u).ok().filter(|&p| p > 0)
            } else if let Some(i) = num.as_i64() {
                u16::try_from(i).ok().filter(|&p| p > 0)
            } else {
                None
            }
        }
        serde_yaml::Value::String(text) => text.trim().parse::<u16>().ok().filter(|&p| p > 0),
        _ => None,
    }
}

fn extract_proxy_protocol(proxy: &serde_yaml::Mapping) -> Option<String> {
    let raw = proxy
        .get(serde_yaml::Value::String("type".to_owned()))
        .and_then(yaml_str)?;
    let normalized = normalize_protocol(raw);
    (!normalized.is_empty()).then_some(normalized)
}

fn extract_proxy_server(proxy: &serde_yaml::Mapping) -> Option<String> {
    let raw = proxy
        .get(serde_yaml::Value::String("server".to_owned()))
        .and_then(yaml_str)?;
    let normalized = normalize_server(raw);
    (!normalized.is_empty()).then_some(normalized)
}

fn format_host_for_port(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

fn unwrap_tagged(value: &serde_yaml::Value) -> &serde_yaml::Value {
    match value {
        serde_yaml::Value::Tagged(tagged) => unwrap_tagged(&tagged.value),
        other => other,
    }
}

fn yaml_str(value: &serde_yaml::Value) -> Option<&str> {
    match unwrap_tagged(value) {
        serde_yaml::Value::String(text) => Some(text.as_str()),
        _ => None,
    }
}

fn encode_u64(out: &mut Vec<u8>, value: u64) {
    out.push(b'U');
    out.extend_from_slice(&value.to_be_bytes());
}

fn encode_string(out: &mut Vec<u8>, value: &str) {
    out.push(b'S');
    out.extend_from_slice(&(value.len() as u64).to_be_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn encode_canonical_value(out: &mut Vec<u8>, value: &serde_yaml::Value) {
    match value {
        serde_yaml::Value::Null => out.push(b'N'),
        serde_yaml::Value::Bool(flag) => {
            out.push(b'B');
            out.push(u8::from(*flag));
        }
        serde_yaml::Value::Number(num) => {
            if let Some(u) = num.as_u64() {
                encode_u64(out, u);
            } else if let Some(i) = num.as_i64() {
                out.push(b'I');
                out.extend_from_slice(&i.to_be_bytes());
            } else if let Some(f) = num.as_f64() {
                out.push(b'F');
                let normalized = if f == 0.0 { 0.0_f64 } else { f };
                out.extend_from_slice(&normalized.to_bits().to_be_bytes());
            } else {
                out.push(b'N');
            }
        }
        serde_yaml::Value::String(text) => encode_string(out, text),
        serde_yaml::Value::Sequence(items) => {
            out.push(b'A');
            out.extend_from_slice(&(items.len() as u64).to_be_bytes());
            for item in items {
                encode_canonical_value(out, item);
            }
        }
        serde_yaml::Value::Mapping(map) => {
            let mut entries: Vec<(Vec<u8>, &serde_yaml::Value)> = Vec::with_capacity(map.len());
            for (k, v) in map {
                let mut key_buf = Vec::new();
                encode_canonical_value(&mut key_buf, k);
                entries.push((key_buf, v));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));

            out.push(b'M');
            out.extend_from_slice(&(entries.len() as u64).to_be_bytes());
            for (key_buf, val) in entries {
                out.extend_from_slice(&key_buf);
                encode_canonical_value(out, val);
            }
        }
        serde_yaml::Value::Tagged(tagged) => {
            let tag = tagged.tag.to_string();
            out.push(b'T');
            out.extend_from_slice(&(tag.len() as u64).to_be_bytes());
            out.extend_from_slice(tag.as_bytes());
            encode_canonical_value(out, &tagged.value);
        }
    }
}
