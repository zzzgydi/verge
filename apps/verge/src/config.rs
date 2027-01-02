mod transfer;
pub use transfer::{
    PortableAutomation, PortableSettingsBundle, TRANSFER_FILE_VERSION, export_portable_settings,
    parse_portable_settings, portable_settings_preview,
};
mod mcp;
pub use mcp::{
    FileMcpStore, MAX_CLIENT_METADATA_BYTES, MAX_CLIENT_NAME_CHARS, MAX_CLIENT_REDIRECT_URIS,
    RegisteredOAuthClient, StoredOAuthToken, generate_static_token,
    validate_registered_client_bounds,
};
pub mod composed;
mod dns_inspect;
pub mod lock;
pub mod metrics;
mod network;
pub mod network_test;
pub mod nodes;
pub mod paths;
pub mod pipeline;
mod preview;
pub(crate) mod quarantine;
pub mod rulesets;
pub use composed::{
    ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRoute, ComposedRouting,
    ComposedYamlOutput, RESERVED_COMPOSED_MERGE_KEYS, compose_profile_yaml,
    parse_composed_verge_merge_yaml, validate_agent_composed_recipe,
    validate_agent_composed_recipe_update, validate_composed_verge_merge,
};
pub use lock::{
    PROFILE_LOCK_VERSION, ProfileLock, RenamedProxy, SelectorReselection, SubscriptionDiff,
    compute_selector_reselections, diff_subscription_yamls, load_profile_lock,
    reconcile_subscription_node_ids, save_profile_lock,
};
pub use metrics::{
    IpFamilyObservation, MAX_NODE_METRICS_ENTRIES, NODE_METRICS_VERSION, NodeMetricsEntry,
    NodeMetricsFile, NodeMetricsKey, NodeMetricsStore, compute_route_revision,
    compute_route_revision_from_fps,
};
pub use nodes::{
    ImportedProxy, ManualNodeRecord, NODE_ID_LEN, NodePipelineReference, NodeStore, NodesFile,
    UpsertManualNodeInput, compute_auto_name, compute_endpoint_fingerprint,
    compute_proxy_content_fingerprint, is_valid_node_id, parse_proxy_uri, parse_proxy_yaml,
    redact_manual_node_for_mcp, validate_agent_proxy_mapping,
};
pub use paths::DataPaths;
use pipeline::redact::{
    ensure_no_redacted_placeholders, is_redacted_placeholder_value, restore_redacted_yaml_value,
};
pub use pipeline::{
    AGENT_ALLOWED_PIPELINE_KEYS, DANGEROUS_AGENT_INBOUND_CONTROL_KEYS, PINNED_ROUTES_STEP_ID,
    PROTECTED_AGENT_NETWORK_KEYS, PipelineConfig, PipelineOp, PipelineStep, RESERVED_PIPELINE_KEYS,
};
use std::fmt::Write as _;
mod scripts;
pub use scripts::ScriptState;
mod tailscale;
mod tap;
pub use preview::ConfigPreview;
pub(crate) use preview::read_bounded;
pub(crate) use quarantine::{
    ConfigLoadError, StartupQuarantineSession, format_serde_json_error,
    open_regular_file_nonblocking, read_bounded_config, read_config_file,
};
use scripts::CompileMode;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
};
pub(crate) use tailscale::exit_node_map as tailscale_exit_node_map;
pub(crate) use tap::loop_guard_clause as tap_loop_guard_clause;

use crate::domain::{
    AppError, ApplicationSettings, ErrorCode, ProfileId, ProxyEndpoint, SettingsFieldChange,
};
pub use crate::domain::{Profile, ProfileSource, UpdatePolicy};
pub(crate) fn restore_runtime_artifact(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    atomic_write_private(path, bytes).map_err(storage_error)
}
use serde::{Deserialize, Serialize};

pub(crate) type TrayMetadataCache = Option<([u8; 32], std::sync::Arc<ProxySnapshotMetadata>)>;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProxySnapshotMetadata {
    pub group_order: Vec<String>,
    pub tailscale_exit_nodes: std::collections::HashMap<String, bool>,
}

pub(crate) const MANIFEST_VERSION: u32 = 2;
const SETTINGS_VERSION: u32 = 1;
// Includes JSON escaping of the permitted 64 KiB PAC script.
const SETTINGS_FILE_LIMIT: usize = 1024 * 1024;
pub const EMPTY_PIPELINE_YAML: &str = "version: 1\nsteps: []\n";

/// Parse either a `pipeline.yaml` v1 document (`version: 1` + `steps: [...]`) OR
/// plain Clash/Mihomo YAML overrides (automatically wrapped into a single `raw-yaml`
/// step preserving 100% of `# comments` and formatting verbatim).
///
/// Legacy `0.1.x` Format A (`rules: [{key, op, items}]`) is rejected.
/// Returns `(parsed_pipeline, verbatim_yaml_to_persist)`.
pub fn parse_pipeline_or_clash_yaml(yaml: &str) -> Result<(PipelineConfig, String), AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    if cleaned.trim().is_empty() {
        return Ok((PipelineConfig::default(), EMPTY_PIPELINE_YAML.to_owned()));
    }
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid pipeline YAML: {error}"),
        )
    })?;
    if value.is_null() {
        let verbatim = if cleaned.contains('#') {
            cleaned.to_owned()
        } else {
            EMPTY_PIPELINE_YAML.to_owned()
        };
        return Ok((PipelineConfig::default(), verbatim));
    }
    let serde_yaml::Value::Mapping(mapping) = value else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "invalid pipeline YAML: root must be a YAML mapping",
        ));
    };
    if mapping.is_empty() {
        let verbatim = if cleaned.contains('#') {
            cleaned.to_owned()
        } else {
            EMPTY_PIPELINE_YAML.to_owned()
        };
        return Ok((PipelineConfig::default(), verbatim));
    }

    let has_pipeline_root = mapping.contains_key(serde_yaml::Value::String("version".into()))
        || mapping.contains_key(serde_yaml::Value::String("steps".into()));
    if has_pipeline_root {
        let parsed = pipeline::parse_pipeline_yaml(cleaned)?;
        // Preserve exact raw pipeline.yaml text verbatim on disk so comments both
        // inside and outside `raw-yaml` steps round-trip 100% byte-for-byte.
        return Ok((parsed, cleaned.to_owned()));
    }

    // Empty `rules: []` / `rules: null` with no other keys is treated as an empty pipeline.
    if mapping.len() == 1
        && let Some(rules_val) = mapping.get(serde_yaml::Value::String("rules".into()))
    {
        match rules_val {
            serde_yaml::Value::Null => {
                let verbatim = if cleaned.contains('#') {
                    cleaned.to_owned()
                } else {
                    EMPTY_PIPELINE_YAML.to_owned()
                };
                return Ok((PipelineConfig::default(), verbatim));
            }
            serde_yaml::Value::Sequence(items) if items.is_empty() => {
                let verbatim = if cleaned.contains('#') {
                    cleaned.to_owned()
                } else {
                    EMPTY_PIPELINE_YAML.to_owned()
                };
                return Ok((PipelineConfig::default(), verbatim));
            }
            _ => {}
        }
    }

    // Plain Clash/Mihomo YAML override: wrap verbatim into a single `raw-yaml` step.
    // `RawYamlOp::validate` rejects Format A (`rules: [{key, op, ...}]`) and reserved keys.
    let wrapped = PipelineConfig {
        version: pipeline::PIPELINE_SCHEMA_VERSION,
        steps: vec![PipelineStep {
            id: "raw-yaml".to_owned(),
            name: "Raw YAML".to_owned(),
            enabled: true,
            on_missing: pipeline::OnMissing::Error,
            op: PipelineOp::RawYaml(pipeline::RawYamlOp {
                yaml: cleaned.to_owned(),
            }),
        }],
    };
    wrapped.validate()?;
    let serialized = pipeline::serialize_pipeline_yaml(&wrapped)?;
    Ok((wrapped, serialized))
}

/// Parse a `pipeline.yaml` v1 or plain Clash YAML override into a validated `PipelineConfig`.
pub fn parse_merge_yaml(yaml: &str) -> Result<PipelineConfig, AppError> {
    parse_pipeline_or_clash_yaml(yaml).map(|(config, _)| config)
}

/// Apply a `PipelineConfig` onto a Clash/Mihomo YAML value without JS support (for pure YAML paths).
pub fn apply_merge(
    source: &serde_yaml::Value,
    pipeline_cfg: &PipelineConfig,
) -> Result<serde_yaml::Value, AppError> {
    let uri_parser = |raw_uri: &str| -> Result<pipeline::ResolvedPipelineNode, AppError> {
        let imported = nodes::parse_proxy_uri(raw_uri)?;
        Ok(pipeline::ResolvedPipelineNode {
            effective_name: imported.effective_display_name(),
            proxy: imported.proxy,
        })
    };
    let mut js_runner = |_code: &str, _val: serde_yaml::Value, step_id: &str| {
        Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' requires Boa sandbox context"),
        ))
    };
    let mut ctx =
        pipeline::PipelineCompileContext::new(&mut js_runner).with_uri_parser(&uri_parser);
    let out = pipeline::apply_pipeline_with_context(source, pipeline_cfg, &mut ctx)?;
    Ok(out.value)
}

/// Insert or replace a pinned routing rule inside the reserved `id: "verge-pinned-routes"`
/// (`op: prepend-rules`) step of a `pipeline.yaml` document.
pub fn upsert_pinned_rule(pipeline_yaml: &str, rule: &str) -> Result<String, AppError> {
    let (mut config, _) = parse_pipeline_or_clash_yaml(pipeline_yaml)?;
    pipeline::upsert_pinned_rule_in_pipeline(&mut config, rule)?;
    pipeline::serialize_pipeline_yaml(&config)
}

/// Remove any rule matching `(RULE_TYPE, normalized_pattern)` from the reserved
/// `id: "verge-pinned-routes"` step of a `pipeline.yaml` document.
pub fn remove_pinned_rule_identity(pipeline_yaml: &str, rule: &str) -> Result<String, AppError> {
    let (mut config, _) = parse_pipeline_or_clash_yaml(pipeline_yaml)?;
    pipeline::remove_pinned_rule_from_pipeline(&mut config, rule)?;
    pipeline::serialize_pipeline_yaml(&config)
}

const MAX_PREVIEW_CHANGE_BYTES: usize = 4096;

pub(crate) fn is_sensitive_preview_key(key: &str) -> bool {
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    if compact.contains("passphrase")
        || compact.ends_with("password")
        || compact.ends_with("privatekey")
        || compact.ends_with("publickey")
        || compact.ends_with("presharedkey")
        || compact.ends_with("secret")
        || compact.ends_with("secretkey")
        || compact.ends_with("apikey")
        || compact.ends_with("token")
        || compact == "wsheaders"
        || compact == "httpheaders"
        || compact == "h2headers"
    {
        return true;
    }
    matches!(
        compact.as_str(),
        "password"
            | "uuid"
            | "token"
            | "secret"
            | "externalcontrollersecret"
            | "privatekey"
            | "publickey"
            | "presharedkey"
            | "psk"
            | "username"
            | "users"
            | "tuicserver"
            | "ssconfig"
            | "vmessconfig"
            | "auth"
            | "authentication"
            | "authkey"
            | "authstr"
            | "authpassword"
            | "basicauth"
            | "authorization"
            | "proxyauthorization"
            | "credential"
            | "credentials"
            | "passphrase"
            | "cookie"
            | "headers"
            | "header"
            | "accesskey"
            | "secretkey"
            | "apikey"
            | "clientsecret"
            | "clientkey"
            | "tlskey"
            | "statickey"
            | "tlscryptkey"
            | "shortid"
            | "obfspassword"
            | "encryption"
            | "overrideexpr"
            | "url"
            | "urls"
    )
}

pub(crate) fn should_redact_preview_entry(key: &str, value: &serde_yaml::Value) -> bool {
    if !is_sensitive_preview_key(key) {
        return false;
    }
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    if compact == "encryption" {
        return match unwrap_yaml_tagged(value) {
            serde_yaml::Value::Null => false,
            serde_yaml::Value::String(s) => {
                let trimmed = s.trim();
                !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none")
            }
            _ => true,
        };
    }
    true
}

fn yaml_key_as_str(key: &serde_yaml::Value) -> Option<&str> {
    match key {
        serde_yaml::Value::String(text) => Some(text.as_str()),
        serde_yaml::Value::Tagged(tagged) => yaml_key_as_str(&tagged.value),
        _ => None,
    }
}

fn is_dns_url_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "https" | "http" | "tls" | "h3" | "quic" | "doh" | "dot" | "doq"
    )
}

pub(crate) fn redact_dns_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme, _) = trimmed.split_once("://")?;
    if !is_dns_url_scheme(scheme) {
        return None;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return Some("[REDACTED_URL]".into());
    };
    let Some(host) = parsed.host_str() else {
        return Some("[REDACTED_URL]".into());
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    let path = parsed.path();
    let standard_path = matches!(path, "" | "/" | "/dns-query" | "/dns-query/");
    let sensitive_fragment = parsed.fragment().is_some_and(|frag| {
        let lower = frag.to_ascii_lowercase();
        lower.contains("token")
            || lower.contains("secret")
            || lower.contains("key")
            || lower.contains("pass")
            || lower.contains("auth")
    });
    if !has_userinfo && !has_query && standard_path && !sensitive_fragment {
        return Some(trimmed.to_owned());
    }
    let mut out = format!("{}://{host}", parsed.scheme());
    if let Some(port) = parsed.port() {
        write!(out, ":{port}").unwrap();
    }
    if !standard_path {
        out.push_str("/[REDACTED]");
    } else if path == "/dns-query" || path == "/dns-query/" {
        out.push_str("/dns-query");
    } else if path == "/" {
        out.push('/');
    }
    if has_query || (has_userinfo && standard_path) {
        out.push_str("?[REDACTED]");
    }
    if let Some(fragment) = parsed.fragment()
        && !fragment.is_empty()
        && !sensitive_fragment
    {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

pub(crate) fn redact_dns_urls_in_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let mut cursor = 0;
        while cursor < line.len() {
            let rest = &line[cursor..];
            if let Some(delim_idx) = rest.find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']' | '{' | '}')
            }) {
                let token = &rest[..delim_idx];
                if let Some(redacted) = redact_dns_url(token) {
                    out.push_str(&redacted);
                } else {
                    out.push_str(token);
                }
                let ch = rest[delim_idx..].chars().next().unwrap();
                out.push(ch);
                cursor += delim_idx + ch.len_utf8();
            } else {
                if let Some(redacted) = redact_dns_url(rest) {
                    out.push_str(&redacted);
                } else {
                    out.push_str(rest);
                }
                break;
            }
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
struct YamlRedactContext {
    dns: bool,
    geox_url: bool,
    tls: bool,
}

fn is_geox_url_parent_key(key: &str) -> bool {
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    compact == "geoxurl"
}

fn is_geox_url_field_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "geoip" | "geosite" | "mmdb" | "asn"
    )
}

pub(crate) fn redact_yaml_value(value: &serde_yaml::Value) -> serde_yaml::Value {
    redact_yaml_value_in_context(value, YamlRedactContext::default())
}

fn redact_yaml_value_in_context(
    value: &serde_yaml::Value,
    ctx: YamlRedactContext,
) -> serde_yaml::Value {
    match value {
        serde_yaml::Value::Mapping(map) => {
            let mut redacted = serde_yaml::Mapping::with_capacity(map.len());
            for (key, val) in map {
                let key_name = yaml_key_as_str(key);
                let next_key = redact_yaml_value_in_context(key, ctx);
                let child_ctx = YamlRedactContext {
                    dns: ctx.dns || key_name.is_some_and(|name| name.eq_ignore_ascii_case("dns")),
                    geox_url: ctx.geox_url || key_name.is_some_and(is_geox_url_parent_key),
                    tls: ctx.tls || key_name.is_some_and(|name| name.eq_ignore_ascii_case("tls")),
                };
                let next_val = if key_name
                    .is_some_and(|name| should_redact_preview_entry(name, val))
                    || (ctx.tls
                        && key_name.is_some_and(|name| {
                            matches!(
                                name.trim().to_ascii_lowercase().as_str(),
                                "key" | "private-key" | "private_key"
                            )
                        }))
                {
                    serde_yaml::Value::String("[REDACTED]".into())
                } else if ctx.geox_url
                        && key_name.is_some_and(is_geox_url_field_key)
                        && unwrap_yaml_tagged(val)
                            .as_str()
                            .is_some_and(|text| !text.trim().is_empty())
                    {
                        serde_yaml::Value::String("[REDACTED_URL]".into())
                    } else {
                        redact_yaml_value_in_context(val, child_ctx)
                    };
                redacted.insert(next_key, next_val);
            }
            serde_yaml::Value::Mapping(redacted)
        }
        serde_yaml::Value::Sequence(items) => serde_yaml::Value::Sequence(
            items
                .iter()
                .map(|item| redact_yaml_value_in_context(item, ctx))
                .collect(),
        ),
        serde_yaml::Value::Tagged(tagged) => {
            serde_yaml::Value::Tagged(Box::new(serde_yaml::value::TaggedValue {
                tag: tagged.tag.clone(),
                value: redact_yaml_value_in_context(&tagged.value, ctx),
            }))
        }
        serde_yaml::Value::String(text) if ctx.geox_url && text.contains("://") => {
            serde_yaml::Value::String("[REDACTED_URL]".into())
        }
        serde_yaml::Value::String(text) if ctx.dns => {
            if let Some(redacted) = redact_dns_url(text) {
                serde_yaml::Value::String(redacted)
            } else if text.contains("://") && (text.contains('@') || text.contains('?')) {
                serde_yaml::Value::String("[REDACTED_URL]".into())
            } else {
                serde_yaml::Value::String(text.clone())
            }
        }
        serde_yaml::Value::String(text)
            if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") =>
        {
            serde_yaml::Value::String("[REDACTED]".into())
        }
        serde_yaml::Value::String(text)
            if text.contains("://") && (text.contains('@') || text.contains('?')) =>
        {
            serde_yaml::Value::String("[REDACTED_URL]".into())
        }
        other => other.clone(),
    }
}

fn unwrap_yaml_tagged(value: &serde_yaml::Value) -> &serde_yaml::Value {
    match value {
        serde_yaml::Value::Tagged(tagged) => unwrap_yaml_tagged(&tagged.value),
        other => other,
    }
}

pub(crate) fn restore_and_validate_profile_yaml(
    original_yaml: Option<&str>,
    candidate_yaml: &str,
) -> Result<String, AppError> {
    let mut candidate = parse_yaml_mapping(candidate_yaml)?;
    let restored = if let Some(original_str) = original_yaml {
        let original = parse_yaml_mapping(original_str)?;
        restore_redacted_yaml_value(&original, &mut candidate)?
    } else {
        0
    };
    ensure_no_redacted_placeholders(&candidate, "", "YAML")?;
    if restored > 0 {
        serde_yaml::to_string(&candidate).map_err(storage_error)
    } else {
        Ok(candidate_yaml.to_owned())
    }
}

/// Replace redaction placeholders with Mihomo-schema-compatible dummy values solely for
/// read-only `mihomo -t` validation during `verge_preview_script`. Real secrets never
/// enter this value.
pub(crate) fn sanitize_redacted_value_for_mihomo_check(
    value: &serde_yaml::Value,
) -> serde_yaml::Value {
    match value {
        serde_yaml::Value::Mapping(map) => {
            let mut out = serde_yaml::Mapping::with_capacity(map.len());
            for (key, val) in map {
                let key_name = yaml_key_as_str(key).unwrap_or_default();
                let compact: String = key_name
                    .bytes()
                    .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
                    .map(|byte| byte.to_ascii_lowercase() as char)
                    .collect();
                if is_redacted_placeholder_value(val) {
                    match compact.as_str() {
                        "tuicserver" | "ssconfig" | "vmessconfig" => {}
                        "authentication" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                                    "redacted:redacted".into(),
                                )]),
                            );
                        }
                        "headers" | "header" | "wsheaders" | "httpheaders" | "h2headers" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Mapping(serde_yaml::Mapping::new()),
                            );
                        }
                        "url" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "https://redacted.invalid/placeholder".into(),
                                ),
                            );
                        }
                        "urls" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(
                                    "https://redacted.invalid/placeholder".into(),
                                )]),
                            );
                        }
                        "uuid" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "00000000-0000-0000-0000-000000000000".into(),
                                ),
                            );
                        }
                        "publickey" | "privatekey" | "presharedkey" => {
                            out.insert(
                                key.clone(),
                                serde_yaml::Value::String(
                                    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
                                ),
                            );
                        }
                        "shortid" => {
                            out.insert(key.clone(), serde_yaml::Value::String("00000000".into()));
                        }
                        _ => {
                            out.insert(key.clone(), val.clone());
                        }
                    }
                } else {
                    out.insert(key.clone(), sanitize_redacted_value_for_mihomo_check(val));
                }
            }
            serde_yaml::Value::Mapping(out)
        }
        serde_yaml::Value::Sequence(items) => serde_yaml::Value::Sequence(
            items
                .iter()
                .map(sanitize_redacted_value_for_mihomo_check)
                .collect(),
        ),
        serde_yaml::Value::Tagged(tagged) => {
            serde_yaml::Value::Tagged(Box::new(serde_yaml::value::TaggedValue {
                tag: tagged.tag.clone(),
                value: sanitize_redacted_value_for_mihomo_check(&tagged.value),
            }))
        }
        serde_yaml::Value::String(text) if text == "[REDACTED_URL]" => {
            serde_yaml::Value::String("https://redacted.invalid/placeholder".into())
        }
        other => other.clone(),
    }
}

pub(crate) fn redact_merge_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    max_chars: usize,
) -> Result<String, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(String::new());
    }
    if matches!(
        serde_yaml::from_str::<serde_yaml::Value>(cleaned),
        Ok(serde_yaml::Value::Null)
    ) {
        return Ok(String::new());
    }
    let (parsed, _) = parse_pipeline_or_clash_yaml(cleaned)?;
    let redacted_cfg = pipeline::redact_pipeline_config_for_mcp(&parsed);
    let rendered = serde_yaml::to_string(&redacted_cfg).map_err(storage_error)?;
    let scrubbed =
        crate::application::redact_sensitive_text(&rendered, secret, extra_sensitive).into_owned();
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        return Ok(scrubbed);
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    Ok(format!(
        "{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars)"
    ))
}

pub(crate) fn redact_dns_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    max_chars: usize,
) -> Result<String, AppError> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let parsed = parse_yaml_mapping(raw)?;
    let redacted_value = redact_yaml_value_in_context(
        &parsed,
        YamlRedactContext {
            dns: true,
            geox_url: false,
            tls: false,
        },
    );
    let rendered = serde_yaml::to_string(&redacted_value).map_err(storage_error)?;
    let scrubbed =
        crate::application::redact_sensitive_text(&rendered, secret, extra_sensitive).into_owned();
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        return Ok(scrubbed);
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    Ok(format!(
        "{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars)"
    ))
}

pub(crate) fn parse_yaml_mapping(raw: &str) -> Result<serde_yaml::Value, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid YAML: {error}"),
        )
    })?;
    if !value.is_mapping() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        ));
    }
    Ok(value)
}

pub(crate) fn summarize_yaml_counts(value: &serde_yaml::Value) -> (usize, usize, usize) {
    let Some(map) = value.as_mapping() else {
        return (0, 0, 0);
    };
    let count_seq = |key: &str| {
        map.get(serde_yaml::Value::String(key.into()))
            .and_then(serde_yaml::Value::as_sequence)
            .map_or(0, Vec::len)
    };
    (
        count_seq("proxies"),
        count_seq("proxy-groups"),
        count_seq("rules"),
    )
}

pub(crate) fn redact_yaml_str(
    raw: &str,
    secret: &str,
    extra_sensitive: &[&str],
    section: Option<&str>,
    max_chars: usize,
) -> Result<(String, bool, usize, Vec<String>), AppError> {
    let parsed = parse_yaml_mapping(raw)?;
    let mut top_level_keys: Vec<String> = parsed
        .as_mapping()
        .into_iter()
        .flat_map(|map| map.keys())
        .filter_map(|key| key.as_str().map(str::to_owned))
        .collect();
    top_level_keys.sort();

    let target = if let Some(section_key) = section.map(str::trim).filter(|s| !s.is_empty()) {
        let map = parsed.as_mapping().expect("validated YAML mapping");
        let yaml_key = serde_yaml::Value::String(section_key.to_owned());
        let Some(section_val) = map.get(&yaml_key) else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                format!("top-level YAML section '{section_key}' not found"),
            ));
        };
        let mut wrapper = serde_yaml::Mapping::new();
        wrapper.insert(yaml_key, section_val.clone());
        serde_yaml::Value::Mapping(wrapper)
    } else {
        parsed
    };

    let redacted_value = redact_yaml_value(&target);
    let rendered = serde_yaml::to_string(&redacted_value).map_err(storage_error)?;
    let scrubbed =
        crate::application::redact_sensitive_text(&rendered, secret, extra_sensitive).into_owned();
    let total_chars = scrubbed.chars().count();
    if total_chars <= max_chars {
        return Ok((scrubbed, false, total_chars, top_level_keys));
    }
    let truncated: String = scrubbed.chars().take(max_chars).collect();
    let hint = if section.map(str::trim).is_some_and(|s| !s.is_empty()) {
        "increase `max_chars` (up to 262144) to inspect more of this section"
    } else {
        "pass `section` to inspect a specific top-level key or increase `max_chars` (up to 262144)"
    };
    Ok((
        format!("{truncated}\n# ... (truncated at {max_chars} of {total_chars} chars; {hint})"),
        true,
        total_chars,
        top_level_keys,
    ))
}

fn ensure_no_dangerous_inbound_keys_present(
    value: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    let Some(map) = value.as_mapping() else {
        return Ok(());
    };
    for key in DANGEROUS_AGENT_INBOUND_CONTROL_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        if map.get(&yaml_key).is_some_and(|val| !val.is_null()) {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} is not permitted to configure dangerous inbound/control setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

fn render_redacted_preview_for_key(
    key: &str,
    value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> String {
    if should_redact_preview_entry(key, value) {
        return "[REDACTED]".into();
    }
    render_redacted_preview_value(value, secret, extra_sensitive)
}

fn render_redacted_preview_value(
    value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
) -> String {
    let redacted_value = redact_yaml_value(value);
    let rendered = serde_yaml::to_string(&redacted_value).unwrap_or_default();
    let scrubbed =
        crate::application::redact_sensitive_text(rendered.trim_end(), secret, extra_sensitive)
            .into_owned();
    if scrubbed.len() <= MAX_PREVIEW_CHANGE_BYTES {
        return scrubbed;
    }
    let mut end = MAX_PREVIEW_CHANGE_BYTES;
    while end > 0 && !scrubbed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... (truncated)", &scrubbed[..end])
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SettingsFile {
    version: u32,
    settings: ApplicationSettings,
    /// Local restart intent, omitted from portable settings exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    system_proxy_enabled: Option<bool>,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            settings: ApplicationSettings::default(),
            system_proxy_enabled: None,
        }
    }
}

#[derive(Deserialize)]
struct SettingsVersionHeader {
    version: u32,
}

impl SettingsFile {
    fn load_typed(path: &Path) -> Result<Self, ConfigLoadError> {
        let Some(bytes) = read_bounded_config(path, SETTINGS_FILE_LIMIT)? else {
            return Ok(Self::default());
        };
        let header: SettingsVersionHeader = serde_json::from_slice(&bytes).map_err(|_| {
            ConfigLoadError::Incompatible(storage_error("Invalid application settings file"))
        })?;
        if header.version != SETTINGS_VERSION {
            return Err(ConfigLoadError::Incompatible(AppError::new(
                ErrorCode::ValidationFailed,
                format!("unsupported settings version {}", header.version),
            )));
        }
        let file: Self = serde_json::from_slice(&bytes).map_err(|_| {
            ConfigLoadError::Incompatible(storage_error("Invalid application settings file"))
        })?;
        file.settings
            .validate()
            .map_err(ConfigLoadError::Incompatible)?;
        Ok(file)
    }

    fn load(path: &Path) -> Result<Self, AppError> {
        Self::load_typed(path).map_err(ConfigLoadError::into_app_error)
    }

    pub(crate) fn persist(&self, path: &Path) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(self).map_err(storage_error)?;
        if bytes.len() > SETTINGS_FILE_LIMIT {
            return Err(storage_error("Application settings file is too large"));
        }
        atomic_write_private(path, &bytes).map_err(storage_error)
    }
}

/// Single-writer atomic read-modify-write on `config/settings.json` (no `settings.lock`).
pub(crate) fn with_settings_file<T>(
    data_directory: &Path,
    update: impl FnOnce(&mut SettingsFile, &Path) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let paths = DataPaths::new(data_directory);
    DataPaths::ensure_private_dir(&paths.config_dir()).map_err(storage_error)?;
    let path = paths.settings_file();
    let mut file = SettingsFile::load(&path)?;
    update(&mut file, &path)
}

/// 逐字段(old→new)差异列表,供导入前预览。按 JSON 顶层键比较,
/// ApplicationSettings 新增字段时自动纳入。
pub fn diff_application_settings(
    current: &ApplicationSettings,
    incoming: &ApplicationSettings,
) -> Vec<SettingsFieldChange> {
    let current = serde_json::to_value(current).unwrap_or_default();
    let incoming = serde_json::to_value(incoming).unwrap_or_default();
    let (Some(current), Some(incoming)) = (current.as_object(), incoming.as_object()) else {
        return Vec::new();
    };
    let mut changes = incoming
        .iter()
        .filter(|(field, new)| current.get(*field) != Some(*new))
        .map(|(field, new)| SettingsFieldChange {
            field: field.clone(),
            old: current
                .get(field)
                .map_or_else(|| "null".into(), render_json_value),
            new: render_json_value(new),
        })
        .collect::<Vec<_>>();
    changes.sort_by(|left, right| left.field.cmp(&right.field));
    changes
}

fn render_json_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct FileSettingsStore {
    data_dir: PathBuf,
    settings: ApplicationSettings,
    system_proxy_enabled: bool,
}

impl FileSettingsStore {
    pub fn open(data_directory: impl AsRef<Path>) -> Result<Self, AppError> {
        let data_dir = data_directory.as_ref().to_path_buf();
        let path = DataPaths::new(&data_dir).settings_file();
        let file = SettingsFile::load(&path)?;
        Ok(Self {
            data_dir,
            settings: file.settings,
            system_proxy_enabled: file.system_proxy_enabled.unwrap_or(false),
        })
    }

    pub(crate) fn open_with_quarantine(
        data_directory: impl AsRef<Path>,
        quarantine: &mut StartupQuarantineSession,
    ) -> Result<Self, AppError> {
        let data_dir = data_directory.as_ref().to_path_buf();
        let path = DataPaths::new(&data_dir).settings_file();
        let file = quarantine.load_or_quarantine(
            &path,
            SettingsFile::load_typed,
            SettingsFile::default,
        )?;
        Ok(Self {
            data_dir,
            settings: file.settings,
            system_proxy_enabled: file.system_proxy_enabled.unwrap_or(false),
        })
    }

    pub fn get(&self) -> &ApplicationSettings {
        &self.settings
    }

    pub fn update(&mut self, settings: ApplicationSettings) -> Result<(), AppError> {
        settings.validate()?;
        with_settings_file(&self.data_dir, |file, path| {
            file.settings = settings.clone();
            file.persist(path)
        })?;
        self.settings = settings;
        Ok(())
    }

    pub(crate) fn system_proxy_enabled(&self) -> bool {
        self.system_proxy_enabled
    }

    pub(crate) fn set_system_proxy_enabled(&mut self, enabled: bool) -> Result<(), AppError> {
        if self.system_proxy_enabled != enabled {
            with_settings_file(&self.data_dir, |file, path| {
                file.system_proxy_enabled = Some(enabled);
                file.persist(path)
            })?;
            self.system_proxy_enabled = enabled;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    selected: Option<ProfileId>,
    profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    global_pipeline_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    profile_pipeline_enabled: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    global_script_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    profile_script_enabled: BTreeMap<String, bool>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: MANIFEST_VERSION,
            selected: None,
            profiles: Vec::new(),
            global_pipeline_enabled: None,
            profile_pipeline_enabled: BTreeMap::new(),
            global_script_enabled: None,
            profile_script_enabled: BTreeMap::new(),
        }
    }
}

/// Detailed pipeline reference to a manual node (used for delete guard & MCP).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DetailedNodeReference {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
    pub pipeline_enabled: bool,
    pub step_id: String,
    pub step_name: String,
    pub step_enabled: bool,
}

pub(crate) fn subscription_node_ref(profile_id: &str, node_id: &str) -> String {
    format!("sub:{profile_id}:{node_id}")
}

fn parse_source_proxies_by_name(
    raw_yaml: &str,
) -> std::collections::HashMap<String, serde_yaml::Mapping> {
    let cleaned = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(raw_yaml);
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(cleaned) else {
        return std::collections::HashMap::new();
    };
    let Some(proxies) = root.get("proxies").and_then(serde_yaml::Value::as_sequence) else {
        return std::collections::HashMap::new();
    };
    let mut by_name = std::collections::HashMap::with_capacity(proxies.len());
    for item in proxies {
        let Some(map) = item.as_mapping() else {
            continue;
        };
        let Some(name) = map
            .get(serde_yaml::Value::String("name".to_owned()))
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let mut normalized = map.clone();
        normalized.insert(
            serde_yaml::Value::String("name".to_owned()),
            serde_yaml::Value::String(name.to_owned()),
        );
        by_name.insert(name.to_owned(), normalized);
    }
    by_name
}

pub(super) struct SubscriptionNodeIndex {
    by_id: std::collections::HashMap<String, (ProfileId, String)>,
    parsed_profiles:
        std::collections::HashMap<String, std::collections::HashMap<String, serde_yaml::Mapping>>,
}

impl SubscriptionNodeIndex {
    pub(crate) fn profile_for_node(&self, node_id: &str) -> Option<ProfileId> {
        self.by_id.get(node_id).map(|(id, _)| id.clone())
    }

    pub(super) fn build(store: &FileProfileStore) -> Self {
        let mut by_id = std::collections::HashMap::new();
        let paths = store.paths();
        for profile in &store.manifest.profiles {
            if profile.is_composed() {
                continue;
            }
            let Ok(Some(lock)) =
                lock::load_profile_lock(&paths.profile_lock_file(profile.id.as_str()))
            else {
                continue;
            };
            for (name, node_id) in lock.node_ids {
                by_id
                    .entry(node_id)
                    .or_insert_with(|| (profile.id.clone(), name));
            }
        }
        Self {
            by_id,
            parsed_profiles: std::collections::HashMap::new(),
        }
    }

    pub(super) fn resolve(
        &mut self,
        store: &FileProfileStore,
        node_id: &str,
    ) -> Option<(String, String, serde_yaml::Mapping)> {
        let (profile_id, proxy_name) = self.by_id.get(node_id)?.clone();
        let pid_str = profile_id.as_str().to_owned();
        let proxies = self
            .parsed_profiles
            .entry(pid_str.clone())
            .or_insert_with(|| {
                fs::read_to_string(store.profile_path(&profile_id))
                    .map(|raw| parse_source_proxies_by_name(&raw))
                    .unwrap_or_default()
            });
        let proxy = proxies.get(&proxy_name)?.clone();
        Some((pid_str, proxy_name, proxy))
    }
}

/// Static proxy node parsed from a profile's `source.yaml` (`proxies[]`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscriptionNodeEntry {
    pub node_id: String,
    pub node_ref: String,
    pub profile_id: String,
    pub profile_name: String,
    pub name: String,
    pub protocol: String,
    pub content_fp: String,
    pub endpoint_fp: Option<String>,
    pub hidden: bool,
    pub proxy: serde_yaml::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct ListenerSettings {
    mixed_port: Option<u16>,
    port: Option<u16>,
    socks_port: Option<u16>,
}

impl ListenerSettings {
    pub(crate) fn mixed(&self) -> Option<u16> {
        self.mixed_port.filter(|port| *port > 0)
    }

    pub(crate) fn http(&self) -> Option<u16> {
        self.mixed().or_else(|| self.port.filter(|port| *port > 0))
    }

    pub(crate) fn socks(&self) -> Option<u16> {
        self.mixed()
            .or_else(|| self.socks_port.filter(|port| *port > 0))
    }
}

#[derive(Clone, Debug)]
pub struct FileProfileStore {
    root: PathBuf,
    manifest: Manifest,
    nodes: NodeStore,
    metrics: NodeMetricsStore,
    merge: PipelineConfig,
    merge_draft: PipelineConfig,
    merge_raw: Option<String>,
    profile_merges: BTreeMap<String, PipelineConfig>,
    profile_merge_drafts: BTreeMap<String, PipelineConfig>,
    profile_merge_raws: BTreeMap<String, String>,
    network: Option<crate::domain::CoreNetworkSettings>,
    internal_socket: Option<PathBuf>,
    keychain_service: Option<String>,
    runtime_tun: Option<bool>,
    tun_device: Option<(String, bool)>,
    tap_injection: Option<crate::tap::TapRuntimeInjection>,
    dev_mode: bool,
    profile_instances: BTreeMap<String, (u64, i64)>,
    next_profile_instance: u64,
}

fn load_manifest_typed(path: &Path) -> Result<Manifest, ConfigLoadError> {
    let Some(bytes) = read_config_file(path, None)? else {
        return Ok(Manifest::default());
    };
    parse_manifest(&bytes).map_err(ConfigLoadError::Incompatible)
}

fn load_pipeline_typed(
    path: &Path,
    label: &str,
) -> Result<Option<(PipelineConfig, String)>, ConfigLoadError> {
    let Some(bytes) = read_config_file(path, None)? else {
        return Ok(None);
    };
    let raw = String::from_utf8(bytes).map_err(|error| {
        ConfigLoadError::Incompatible(AppError::new(
            ErrorCode::StorageFailed,
            format!("invalid {label} config: {error}"),
        ))
    })?;
    let (parsed, _) = parse_pipeline_or_clash_yaml(&raw).map_err(|error| {
        ConfigLoadError::Incompatible(AppError::new(
            ErrorCode::StorageFailed,
            format!("invalid {label} config: {}", error.message),
        ))
    })?;
    Ok(Some((parsed, raw)))
}

impl FileProfileStore {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        Self::open_inner(root.into(), None, None)
    }

    pub fn open_with_keychain(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        Self::open_inner(root.into(), Some("com.zzzgydi.verge.network".into()), None)
    }

    pub fn open_for_channel(
        root: impl Into<PathBuf>,
        channel: crate::identity::AppChannel,
    ) -> Result<Self, AppError> {
        let mut store =
            Self::open_inner(root.into(), Some(channel.network_service().into()), None)?;
        store.dev_mode = channel.is_dev();
        Ok(store)
    }

    pub(crate) fn open_for_channel_with_quarantine(
        root: impl Into<PathBuf>,
        channel: crate::identity::AppChannel,
        quarantine: &mut StartupQuarantineSession,
    ) -> Result<Self, AppError> {
        let mut store = Self::open_inner(
            root.into(),
            Some(channel.network_service().into()),
            Some(quarantine),
        )?;
        store.dev_mode = channel.is_dev();
        Ok(store)
    }

    pub(crate) fn paths(&self) -> DataPaths {
        DataPaths::new(&self.root)
    }

    fn open_inner(
        root: PathBuf,
        keychain_service: Option<String>,
        mut quarantine: Option<&mut StartupQuarantineSession>,
    ) -> Result<Self, AppError> {
        let paths = DataPaths::new(&root);
        DataPaths::ensure_private_dir(&paths.config_dir()).map_err(storage_error)?;
        DataPaths::ensure_private_dir(&paths.profiles_dir()).map_err(storage_error)?;
        DataPaths::ensure_private_dir(&paths.compiled_dir()).map_err(storage_error)?;
        let path = paths.profiles_manifest_file();
        let manifest = match quarantine.as_deref_mut() {
            Some(session) => {
                session.load_or_quarantine(&path, load_manifest_typed, Manifest::default)?
            }
            None => load_manifest_typed(&path).map_err(ConfigLoadError::into_app_error)?,
        };
        pipeline::ensure_pipeline_schema_file(&paths.profiles_dir())?;
        let global_pipeline_path = paths.global_pipeline_file();
        let global_loaded = match quarantine.as_deref_mut() {
            Some(session) => session.load_or_quarantine(
                &global_pipeline_path,
                |p| load_pipeline_typed(p, "global pipeline"),
                || None,
            )?,
            None => load_pipeline_typed(&global_pipeline_path, "global pipeline")
                .map_err(ConfigLoadError::into_app_error)?,
        };
        let (merge_draft, merge_raw) = match global_loaded {
            Some((parsed, raw)) => (parsed, Some(raw)),
            None => (PipelineConfig::default(), None),
        };
        let global_enabled = manifest
            .global_pipeline_enabled
            .unwrap_or(!merge_draft.steps.is_empty());
        let merge = if global_enabled {
            merge_draft.clone()
        } else {
            PipelineConfig::default()
        };
        let mut profile_merges = BTreeMap::new();
        let mut profile_merge_drafts = BTreeMap::new();
        let mut profile_merge_raws = BTreeMap::new();
        for profile in &manifest.profiles {
            let profile_dir = paths.profile_dir(profile.id.as_str());
            if profile_dir.is_dir() {
                pipeline::ensure_pipeline_schema_file(&profile_dir)?;
            }
            let pipeline_file = paths.profile_pipeline_file(profile.id.as_str());
            let loaded = match quarantine.as_deref_mut() {
                Some(session) => session.load_or_quarantine(
                    &pipeline_file,
                    |p| load_pipeline_typed(p, "profile pipeline"),
                    || None,
                )?,
                None => load_pipeline_typed(&pipeline_file, "profile pipeline")
                    .map_err(ConfigLoadError::into_app_error)?,
            };
            if let Some((profile_pipeline, content)) = loaded {
                let key = profile.id.as_str().to_owned();
                if !profile_pipeline.steps.is_empty() {
                    let enabled = manifest
                        .profile_pipeline_enabled
                        .get(&key)
                        .copied()
                        .unwrap_or(true);
                    if enabled {
                        profile_merges.insert(key.clone(), profile_pipeline.clone());
                    }
                    profile_merge_drafts.insert(key.clone(), profile_pipeline);
                }
                profile_merge_raws.insert(key, content);
            }
        }
        let nodes = match quarantine.as_deref_mut() {
            Some(session) => NodeStore::open_with_quarantine(&paths, session)?,
            None => NodeStore::open(&paths)?,
        };
        let metrics = match quarantine.as_deref_mut() {
            Some(session) => NodeMetricsStore::open_with_quarantine(&paths, session)?,
            None => NodeMetricsStore::open(&paths)?,
        };
        let network = match quarantine {
            Some(session) => {
                network::load_with_quarantine(&root, keychain_service.as_deref(), session)?
            }
            None => network::load(&root, keychain_service.as_deref())?,
        };
        let mut profile_instances = BTreeMap::new();
        let mut next_profile_instance = 0u64;
        for profile in &manifest.profiles {
            next_profile_instance = next_profile_instance.saturating_add(1);
            profile_instances.insert(
                profile.id.as_str().to_owned(),
                (next_profile_instance, profile.updated_at),
            );
        }
        let store = Self {
            root,
            manifest,
            nodes,
            metrics,
            merge,
            merge_draft,
            merge_raw,
            profile_merges,
            profile_merge_drafts,
            profile_merge_raws,
            network,
            internal_socket: None,
            keychain_service,
            runtime_tun: None,
            tun_device: None,
            tap_injection: None,
            dev_mode: false,
            profile_instances,
            next_profile_instance,
        };
        store.backfill_missing_profile_lock_node_ids();
        Ok(store)
    }

    fn backfill_missing_profile_lock_node_ids(&self) {
        let paths = self.paths();
        for profile in &self.manifest.profiles {
            if profile.is_composed() {
                continue;
            }
            let Ok(raw_bytes) = fs::read(self.profile_path(&profile.id)) else {
                continue;
            };
            let Ok(raw_yaml) = String::from_utf8(raw_bytes) else {
                continue;
            };
            let Some(proxy_names) = extract_source_proxy_names(&raw_yaml) else {
                continue;
            };
            if proxy_names.is_empty() {
                continue;
            }

            let lock_path = paths.profile_lock_file(profile.id.as_str());
            let (existing_lock, refreshed_at) = match lock::load_profile_lock(&lock_path) {
                Ok(Some(existing)) => {
                    let missing_any = proxy_names
                        .iter()
                        .any(|name| !existing.node_ids.contains_key(name));
                    if !missing_any {
                        continue;
                    }
                    let ts = existing.refreshed_at;
                    (Some(existing), ts)
                }
                Ok(None) => (None, profile.updated_at),
                Err(error) => {
                    eprintln!(
                        "[verge] warning: skipping startup node_ids backfill for profile '{}' ({}): {}",
                        profile.name,
                        profile.id.as_str(),
                        error.message
                    );
                    continue;
                }
            };

            if let Err(error) = self
                .build_profile_lock_from_parsed(
                    &profile.id,
                    false,
                    Some(raw_yaml.as_bytes()),
                    existing_lock.as_ref(),
                    &raw_yaml,
                    refreshed_at,
                )
                .and_then(|new_lock| lock::save_profile_lock(&lock_path, &new_lock))
            {
                eprintln!(
                    "[verge] warning: failed to backfill lock.json node_ids for profile '{}' ({}): {}",
                    profile.name,
                    profile.id.as_str(),
                    error.message
                );
            }
        }
    }

    pub fn set_tap_injection(&mut self, injection: Option<crate::tap::TapRuntimeInjection>) {
        self.tap_injection = injection;
    }

    pub fn tap_injection(&self) -> Option<&crate::tap::TapRuntimeInjection> {
        self.tap_injection.as_ref()
    }

    pub(crate) fn profile_instance_meta(&self, id: &ProfileId) -> Option<(u64, i64)> {
        self.profile_instances.get(id.as_str()).copied()
    }

    pub fn list(&self) -> &[Profile] {
        &self.manifest.profiles
    }

    pub fn selected(&self) -> Option<&ProfileId> {
        self.manifest.selected.as_ref()
    }

    pub fn yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        self.require_profile(id)?;
        fs::read_to_string(self.profile_path(id)).map_err(storage_error)
    }

    pub fn yaml_path(&self, id: &ProfileId) -> Result<PathBuf, AppError> {
        self.require_profile(id)?;
        Ok(self.profile_path(id))
    }

    pub fn merge(&self) -> &PipelineConfig {
        &self.merge
    }

    pub fn global_pipeline_draft(&self) -> &PipelineConfig {
        &self.merge_draft
    }

    pub fn global_pipeline_revision(&self) -> String {
        use sha2::{Digest, Sha256};
        let raw = self.merge_raw.as_deref().unwrap_or(EMPTY_PIPELINE_YAML);
        let enabled = self.global_merge_enabled();
        let override_flag = self.manifest.global_pipeline_enabled;
        let payload = serde_json::to_vec(&("global-pipeline:v1", raw, enabled, override_flag))
            .unwrap_or_default();
        hex::encode(Sha256::digest(payload))
    }

    pub fn profile_pipeline_revision(&self, id: &ProfileId) -> Result<String, AppError> {
        use sha2::{Digest, Sha256};
        self.require_profile(id)?;
        let raw = self
            .profile_merge_raws
            .get(id.as_str())
            .map(String::as_str)
            .unwrap_or(EMPTY_PIPELINE_YAML);
        let enabled = self.profile_merge_enabled(id);
        let override_flag = self.profile_merge_enabled_override(id);
        let payload = serde_json::to_vec(&(
            "profile-pipeline:v1",
            id.as_str(),
            raw,
            enabled,
            override_flag,
        ))
        .unwrap_or_default();
        Ok(hex::encode(Sha256::digest(payload)))
    }

    pub fn nodes(&self) -> &NodeStore {
        &self.nodes
    }

    pub fn node_metrics(&self) -> &NodeMetricsStore {
        &self.metrics
    }

    pub(crate) fn record_node_metrics_batch(
        &mut self,
        observations: Vec<NodeMetricsEntry>,
    ) -> Result<Vec<bool>, AppError> {
        self.metrics.record_batch(observations)
    }

    pub(crate) fn save_route_comparison(
        &mut self,
        rows: Vec<NodeMetricsEntry>,
    ) -> Result<(), AppError> {
        self.metrics.replace_routes(rows)
    }

    pub fn remove_node_metrics(&mut self, node_id: &str) -> Result<usize, AppError> {
        self.metrics.remove_node(node_id)
    }

    pub fn upsert_manual_node(
        &mut self,
        input: UpsertManualNodeInput,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<ManualNodeRecord, AppError> {
        let mut saved = self.upsert_manual_nodes_batch(vec![input], expected_revision, now)?;
        Ok(saved.remove(0))
    }

    pub fn upsert_manual_nodes_batch(
        &mut self,
        inputs: Vec<UpsertManualNodeInput>,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<Vec<ManualNodeRecord>, AppError> {
        let reserved = if inputs.iter().any(|item| item.node_id.is_none()) {
            self.collect_pool_lock_node_ids(None)?
        } else {
            HashSet::new()
        };
        self.nodes
            .upsert_batch_avoiding(inputs, expected_revision, now, &reserved)
    }

    pub fn set_manual_node_hidden(
        &mut self,
        node_id: &str,
        hidden: bool,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<ManualNodeRecord, AppError> {
        self.nodes
            .set_manual_hidden(node_id, hidden, expected_revision, now)
    }

    pub fn set_node_ref_hidden(
        &mut self,
        node_ref: &str,
        hidden: bool,
        expected_revision: Option<u64>,
    ) -> Result<bool, AppError> {
        self.nodes
            .set_ref_hidden(node_ref, hidden, expected_revision)
    }

    /// Hide or unhide any pool node (manual or non-Composed subscription) by its
    /// unified 8-char hex `node_id`. Returns `(canonical_node_ref, changed)`.
    pub fn set_pool_node_hidden(
        &mut self,
        node_id: &str,
        hidden: bool,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<(String, bool), AppError> {
        if let Some(existing) = self.nodes.get(node_id) {
            let was_hidden = existing.hidden;
            let node_ref = format!("manual:{node_id}");
            if was_hidden == hidden {
                if let Some(expected) = expected_revision
                    && expected != self.nodes.revision()
                {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "nodes.json revision mismatch: expected {expected}, actual {}",
                            self.nodes.revision()
                        ),
                    ));
                }
                return Ok((node_ref, false));
            }
            self.nodes
                .set_manual_hidden(node_id, hidden, expected_revision, now)?;
            return Ok((node_ref, true));
        }

        if nodes::is_valid_node_id(node_id) {
            let paths = self.paths();
            let mut matched_profile_id: Option<String> = None;
            for profile in &self.manifest.profiles {
                if profile.is_composed() {
                    continue;
                }
                let Ok(Some(lock)) =
                    lock::load_profile_lock(&paths.profile_lock_file(profile.id.as_str()))
                else {
                    continue;
                };
                if lock.node_ids.values().any(|id| id == node_id) {
                    matched_profile_id = Some(profile.id.as_str().to_owned());
                    break;
                }
            }
            if let Some(profile_id) = matched_profile_id {
                let node_ref = subscription_node_ref(&profile_id, node_id);
                let changed = self
                    .nodes
                    .set_ref_hidden(&node_ref, hidden, expected_revision)?;
                return Ok((node_ref, changed));
            }
        }

        Err(AppError::new(
            ErrorCode::NotFound,
            format!("node '{node_id}' not found in node pool"),
        ))
    }

    pub fn rollback_nodes_file(&mut self, previous: NodesFile) -> Result<(), AppError> {
        self.nodes.rollback_file(previous)
    }

    pub fn restore_nodes_contents(
        &mut self,
        nodes: Vec<ManualNodeRecord>,
        hidden_refs: Vec<String>,
    ) -> Result<u64, AppError> {
        let next_ids: HashSet<&str> = nodes.iter().map(|node| node.node_id.as_str()).collect();
        let refs_by_id = self.node_references_by_id();
        let mut blocking = Vec::new();
        for existing in self.nodes.list() {
            if !next_ids.contains(existing.node_id.as_str())
                && let Some(references) = refs_by_id.get(&existing.node_id)
            {
                let details: Vec<String> = references
                    .iter()
                    .map(|r| {
                        let state = if r.step_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        };
                        format!(
                            "{}: step \'{}\' (\"{}\", {state})",
                            r.scope, r.step_id, r.step_name
                        )
                    })
                    .collect();
                blocking.push(format!(
                    "'{}' referenced by [{}]",
                    existing.node_id,
                    details.join("; ")
                ));
            }
        }
        if !blocking.is_empty() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "cannot restore node pool snapshot because it would remove manual node(s) still referenced by pipeline steps: {}",
                    blocking.join(", ")
                ),
            ));
        }
        self.nodes.restore_contents(nodes, hidden_refs)
    }

    pub fn find_detailed_node_references(&self, node_id: &str) -> Vec<DetailedNodeReference> {
        self.node_references_by_id()
            .remove(node_id)
            .unwrap_or_default()
    }

    /// Build once for the whole pool, including disabled steps so they can be repaired.
    pub(crate) fn node_references_by_id(
        &self,
    ) -> std::collections::HashMap<String, Vec<DetailedNodeReference>> {
        let mut refs = std::collections::HashMap::<String, Vec<DetailedNodeReference>>::new();
        let global = std::iter::once((None, &self.merge_draft, self.global_merge_enabled()));
        let profiles = self.manifest.profiles.iter().filter_map(|profile| {
            let draft = self.profile_merge_drafts.get(profile.id.as_str())?;
            Some((
                Some(profile),
                draft,
                self.profile_merge_enabled(&profile.id),
            ))
        });
        for (profile, draft, pipeline_enabled) in global.chain(profiles) {
            for (step_id, step_name, step_enabled, node_id) in pipeline::referenced_node_ids(draft)
            {
                refs.entry(node_id)
                    .or_default()
                    .push(DetailedNodeReference {
                        scope: profile.map_or_else(
                            || "global".to_owned(),
                            |profile| format!("profile:{}", profile.id.as_str()),
                        ),
                        profile_id: profile.map(|profile| profile.id.as_str().to_owned()),
                        profile_name: profile.map(|profile| profile.name.clone()),
                        pipeline_enabled,
                        step_id,
                        step_name,
                        step_enabled,
                    });
            }
        }
        refs
    }

    /// Scan `profiles/global-pipeline.yaml` and EVERY `profiles/<id>/pipeline.yaml`
    /// (enabled AND disabled) returning [`NodePipelineReference`] entries for the
    /// delete reference guard.
    pub fn find_node_references(&self, node_id: &str) -> Vec<NodePipelineReference> {
        self.find_detailed_node_references(node_id)
            .into_iter()
            .map(|r| NodePipelineReference {
                scope: r.scope,
                step_id: r.step_id,
                step_name: r.step_name,
                step_enabled: r.step_enabled,
            })
            .collect()
    }

    fn active_pipeline_nodes(&self) -> impl Iterator<Item = (&str, pipeline::OnMissing)> {
        self.selected()
            .into_iter()
            .flat_map(|selected| {
                std::iter::once(&self.merge).chain(self.profile_merges.get(selected.as_str()))
            })
            .flat_map(|config| &config.steps)
            .filter_map(|step| match &step.op {
                PipelineOp::ProxyNode(pipeline::ProxyNodeOp {
                    target: pipeline::ProxyNodeTarget::NodeId(id),
                    ..
                }) if step.enabled => Some((id.as_str(), step.on_missing)),
                _ => None,
            })
    }

    /// Returns true if the currently selected profile's enabled global or profile
    /// pipeline has at least one enabled step referencing `node_id`.
    pub fn active_profile_references_node(&self, node_id: &str) -> bool {
        self.active_pipeline_nodes().any(|(id, _)| id == node_id)
    }

    fn protect_active_pipeline_nodes(
        &self,
        source: &ProfileId,
        previous: &BTreeMap<String, String>,
        next: Option<&BTreeMap<String, String>>,
    ) -> Result<(), AppError> {
        // A refresh of the selected profile has already compiled against its old
        // lock. Keep every enabled reference in that candidate. Other sources
        // may lose optional nodes, but must leave the active profile compilable.
        let refreshing_selected = self.selected() == Some(source);
        let mut required: HashSet<_> = self
            .active_pipeline_nodes()
            .filter_map(|(id, policy)| {
                (refreshing_selected || policy == pipeline::OnMissing::Error).then_some(id)
            })
            .collect();
        if required.is_empty() {
            return Ok(());
        }
        if let Some(next) = next {
            for id in next.values() {
                required.remove(id.as_str());
            }
        }
        if let Some((name, node_id)) = previous
            .iter()
            .find(|(_, id)| required.contains(id.as_str()))
        {
            let action = if next.is_some() {
                "Refresh"
            } else {
                "Deletion"
            };
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "{action} would remove '{name}' ({node_id}) used by the active Pipeline. Replace or disable the reference first."
                ),
            ));
        }
        Ok(())
    }

    /// Delete a manual node after enforcing the full enabled + disabled pipeline
    /// delete reference guard, and remove any cached node metrics entries for it.
    pub fn delete_manual_node(
        &mut self,
        node_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<(), AppError> {
        let references = self.find_node_references(node_id);
        self.nodes.delete(node_id, &references, expected_revision)?;
        if let Err(error) = self.metrics.remove_node(node_id) {
            eprintln!(
                "[verge] warning: deleted manual:{node_id} but failed to remove its node metrics: {}",
                error.message
            );
        }
        Ok(())
    }

    /// Load minimal `profiles/<id>/lock.json` metadata for `id`.
    pub fn profile_lock(&self, id: &ProfileId) -> Result<Option<lock::ProfileLock>, AppError> {
        self.require_profile(id)?;
        lock::load_profile_lock(&self.paths().profile_lock_file(id.as_str()))
    }

    /// Compute on-demand [`SubscriptionDiff`] between `previous.yaml` and
    /// `source.yaml` using canonical proxy content fingerprints.
    /// Returns `Ok(None)` when `previous.yaml` does not exist yet.
    pub fn profile_subscription_diff(
        &self,
        id: &ProfileId,
    ) -> Result<Option<lock::SubscriptionDiff>, AppError> {
        self.require_profile(id)?;
        let previous = match fs::read_to_string(self.snapshot_path(id)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(storage_error(error)),
        };
        let current = self.yaml(id)?;
        let diff = lock::diff_subscription_yamls(
            &previous,
            &current,
            &nodes::compute_proxy_content_fingerprint,
        )?;
        Ok(Some(diff))
    }

    /// Only the desktop details dialog requests an unredacted mapping.
    pub(crate) fn node_yaml(&self, node_ref: &str, _name: &str) -> Result<String, AppError> {
        let missing = || AppError::new(ErrorCode::NotFound, "Node changed or was removed");
        let proxy = if let Some(id) = node_ref.strip_prefix("manual:") {
            let record = self.nodes.get(id).ok_or_else(missing)?;
            let mut proxy = record.proxy.clone();
            if let Some(map) = proxy.as_mapping_mut() {
                map.insert(
                    serde_yaml::Value::String("name".to_owned()),
                    serde_yaml::Value::String(record.effective_name()),
                );
            }
            proxy
        } else if let Some((profile, node_id)) = node_ref
            .strip_prefix("sub:")
            .and_then(|s| s.split_once(':'))
        {
            let id = ProfileId::parse(profile)?;
            if !nodes::is_valid_node_id(node_id) {
                return Err(missing());
            }
            let idx = self.profile_index(&id)?;
            if self.manifest.profiles[idx].is_composed() {
                return Err(missing());
            }
            let lock_path = self.paths().profile_lock_file(id.as_str());
            if let Ok(Some(lock)) = lock::load_profile_lock(&lock_path) {
                let target_name = lock
                    .node_ids
                    .iter()
                    .find_map(|(proxy_name, mapped_id)| {
                        (mapped_id == node_id).then_some(proxy_name.as_str())
                    })
                    .ok_or_else(missing)?;
                let raw_yaml = fs::read_to_string(self.profile_path(&id)).map_err(|_| missing())?;
                let by_name = parse_source_proxies_by_name(&raw_yaml);
                let map = by_name.get(target_name).cloned().ok_or_else(missing)?;
                serde_yaml::Value::Mapping(map)
            } else {
                self.subscription_nodes(Some(&id))?
                    .into_iter()
                    .find(|entry| entry.node_id == node_id)
                    .ok_or_else(missing)?
                    .proxy
            }
        } else if nodes::is_valid_node_id(node_ref) {
            if let Some(record) = self.nodes.get(node_ref) {
                let mut proxy = record.proxy.clone();
                if let Some(map) = proxy.as_mapping_mut() {
                    map.insert(
                        serde_yaml::Value::String("name".to_owned()),
                        serde_yaml::Value::String(record.effective_name()),
                    );
                }
                proxy
            } else {
                let mut index = SubscriptionNodeIndex::build(self);
                let (_, _, map) = index.resolve(self, node_ref).ok_or_else(missing)?;
                serde_yaml::Value::Mapping(map)
            }
        } else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "No local proxy definition",
            ));
        };
        serde_yaml::to_string(&proxy).map_err(storage_error)
    }

    /// Return all unified node pool proxies (`manual` + non-Composed `Remote`/`Local`
    /// profiles) keyed by their stable 8-char hex `node_id`, with `"name"` populated
    /// on each mapping. Intended for one-shot Composed generation without O(n²) scans.
    pub fn pool_proxies(
        &self,
    ) -> Result<std::collections::HashMap<String, serde_yaml::Mapping>, AppError> {
        self.pool_proxies_for_ids(None)
    }

    pub(crate) fn pool_proxies_for_ids(
        &self,
        needed_ids: Option<&HashSet<&str>>,
    ) -> Result<std::collections::HashMap<String, serde_yaml::Mapping>, AppError> {
        let mut out = std::collections::HashMap::with_capacity(
            needed_ids.map_or_else(|| self.nodes.list().len(), HashSet::len),
        );
        let mut add_manual = |record: &ManualNodeRecord| {
            if let Some(map) = record.proxy_mapping() {
                let mut proxy = map.clone();
                proxy.insert("name".into(), record.effective_name().into());
                out.insert(record.node_id.clone(), proxy);
            }
        };
        if let Some(ids) = needed_ids {
            for record in ids.iter().filter_map(|id| self.nodes.get(id)) {
                add_manual(record);
            }
        } else {
            for record in self.nodes.list() {
                add_manual(record);
            }
        }

        let paths = self.paths();
        for profile in &self.manifest.profiles {
            if profile.is_composed() {
                continue;
            }
            let load_ids = || {
                lock::load_profile_lock(&paths.profile_lock_file(profile.id.as_str()))
                    .map(|lock| lock.map(|lock| lock.node_ids).unwrap_or_default())
            };
            // Check every lock, even after finding all requested IDs: a later
            // source may conflict with a manual node or another subscription.
            let selected_ids = if let Some(ids) = needed_ids {
                let lock_ids = load_ids()?;
                if !lock_ids.values().any(|id| ids.contains(id.as_str())) {
                    continue;
                }
                Some(lock_ids)
            } else {
                None
            };
            let Ok(raw_yaml) = fs::read_to_string(self.profile_path(&profile.id)) else {
                continue;
            };
            let cleaned = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(&raw_yaml);
            let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(cleaned) else {
                continue;
            };
            let Some(proxies) = root.get("proxies").and_then(serde_yaml::Value::as_sequence) else {
                continue;
            };
            let lock_ids = match selected_ids {
                Some(ids) => ids,
                None => {
                    out.reserve(proxies.len());
                    load_ids()?
                }
            };
            for item in proxies {
                let Some(map) = item.as_mapping() else {
                    continue;
                };
                let Some(name) = map
                    .get("name")
                    .and_then(serde_yaml::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let node_id = lock_ids.get(name).ok_or_else(|| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!("Missing node ID for '{}' in profile '{}'. Refresh or save this profile.", name, profile.name),
                    )
                })?;
                if needed_ids.is_some_and(|ids| !ids.contains(node_id.as_str())) {
                    continue;
                }
                let mut proxy = map.clone();
                proxy.insert("name".into(), name.into());
                if out.insert(node_id.clone(), proxy).is_some() {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "Duplicate node ID '{node_id}' in profile '{}'",
                            profile.name
                        ),
                    ));
                }
            }
        }

        Ok(out)
    }

    fn subscription_node_targets(
        &self,
        profile_id: Option<&ProfileId>,
    ) -> Result<Vec<&Profile>, AppError> {
        if let Some(pid) = profile_id {
            let idx = self.profile_index(pid)?;
            let profile = &self.manifest.profiles[idx];
            if profile.is_composed() {
                return Ok(Vec::new());
            }
            Ok(vec![profile])
        } else {
            Ok(self
                .manifest
                .profiles
                .iter()
                .filter(|profile| !profile.is_composed())
                .collect())
        }
    }

    fn subscription_nodes_for_profile(
        &self,
        profile: &Profile,
        paths: &DataPaths,
    ) -> Result<Vec<SubscriptionNodeEntry>, AppError> {
        let Ok(raw_yaml) = fs::read_to_string(self.profile_path(&profile.id)) else {
            return Ok(Vec::new());
        };
        let cleaned = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(&raw_yaml);
        let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(cleaned) else {
            return Ok(Vec::new());
        };
        let Some(proxies) = root.get("proxies").and_then(serde_yaml::Value::as_sequence) else {
            return Ok(Vec::new());
        };
        let lock_ids = lock::load_profile_lock(&paths.profile_lock_file(profile.id.as_str()))?
            .map(|l| l.node_ids)
            .unwrap_or_default();
        let mut entries = Vec::with_capacity(proxies.len());
        for item in proxies {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            let Some(name) = map
                .get(serde_yaml::Value::String("name".to_owned()))
                .and_then(serde_yaml::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let protocol = map
                .get(serde_yaml::Value::String("type".to_owned()))
                .and_then(serde_yaml::Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown".to_owned());
            let content_fp = nodes::compute_proxy_content_fingerprint(map);
            let endpoint_fp = nodes::compute_endpoint_fingerprint(map);
            let node_id = lock_ids.get(name).cloned().ok_or_else(|| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!(
                        "Missing node ID for '{}' in profile '{}'. Refresh or save this profile.",
                        name, profile.name
                    ),
                )
            })?;
            let node_ref = subscription_node_ref(profile.id.as_str(), &node_id);
            let hidden = self.nodes.is_ref_hidden(&node_ref);
            entries.push(SubscriptionNodeEntry {
                node_id,
                node_ref,
                profile_id: profile.id.as_str().to_owned(),
                profile_name: profile.name.clone(),
                name: name.to_owned(),
                protocol,
                content_fp,
                endpoint_fp,
                hidden,
                proxy: item.clone(),
            });
        }
        Ok(entries)
    }

    /// List static proxy nodes parsed from `profiles/<id>/source.yaml` across
    /// one or all non-Composed profiles, pairing each node with its stable 8-char
    /// `node_id` from `lock.json`, `node_ref = sub:<profile_id>:<node_id>`,
    /// `content_fp`, `endpoint_fp`, and `nodes.json`'s `hidden_refs`.
    pub fn subscription_nodes(
        &self,
        profile_id: Option<&ProfileId>,
    ) -> Result<Vec<SubscriptionNodeEntry>, AppError> {
        let targets = self.subscription_node_targets(profile_id)?;
        let paths = self.paths();
        let mut entries = Vec::new();
        for profile in targets {
            entries.extend(self.subscription_nodes_for_profile(profile, &paths)?);
        }
        Ok(entries)
    }

    /// Lenient per-profile variant of [`Self::subscription_nodes`] for node pool
    /// listing: if a single profile has a missing/unindexed or corrupt `lock.json`,
    /// skip only that profile and return a warning instead of aborting the whole pool.
    pub fn subscription_nodes_lenient(
        &self,
        profile_id: Option<&ProfileId>,
    ) -> Result<(Vec<SubscriptionNodeEntry>, Vec<String>), AppError> {
        let targets = self.subscription_node_targets(profile_id)?;
        let paths = self.paths();
        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for profile in targets {
            match self.subscription_nodes_for_profile(profile, &paths) {
                Ok(profile_entries) => entries.extend(profile_entries),
                Err(error) => {
                    warnings.push(format!(
                        "Skipped profile '{}' ({}): {}",
                        profile.name,
                        profile.id.as_str(),
                        error.message
                    ));
                }
            }
        }
        Ok((entries, warnings))
    }

    /// Execute a `PipelineConfig` with Verge's real 9-op compiler context
    /// (NodeStore + non-Composed subscription `node-id` resolver, URI parser,
    /// optional cross-stage `ManagedProxyRegistry`, and Boa 0.22 sandbox for `op: js`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_pipeline_with_boa(
        &self,
        id: &ProfileId,
        profile_name: &str,
        source: &serde_yaml::Value,
        pipeline_cfg: &PipelineConfig,
        scripts_root: Option<&Path>,
        redact_js_input: bool,
        managed_registry: Option<&mut pipeline::ManagedProxyRegistry>,
    ) -> Result<
        (
            serde_yaml::Value,
            Vec<String>,
            Vec<pipeline::PipelineWarning>,
        ),
        AppError,
    > {
        let mut logs = Vec::new();
        let sub_index = std::cell::RefCell::new(None::<SubscriptionNodeIndex>);
        let node_resolver = |node_id: &str| -> Result<pipeline::ResolvedPipelineNode, AppError> {
            if let Some(record) = self.nodes.get(node_id) {
                let proxy = record.proxy_mapping().cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!("manual node '{node_id}' has non-mapping proxy definition"),
                    )
                })?;
                return Ok(pipeline::ResolvedPipelineNode {
                    effective_name: record.effective_name(),
                    proxy,
                });
            }
            if nodes::is_valid_node_id(node_id) {
                let mut slot = sub_index.borrow_mut();
                let index = slot.get_or_insert_with(|| SubscriptionNodeIndex::build(self));
                if let Some((_, effective_name, mut proxy)) = index.resolve(self, node_id) {
                    proxy.remove(serde_yaml::Value::String("name".to_owned()));
                    return Ok(pipeline::ResolvedPipelineNode {
                        effective_name,
                        proxy,
                    });
                }
            }
            Err(AppError::new(
                ErrorCode::NotFound,
                format!("node '{node_id}' not found in node pool"),
            ))
        };
        let uri_parser = |raw_uri: &str| -> Result<pipeline::ResolvedPipelineNode, AppError> {
            let imported = nodes::parse_proxy_uri(raw_uri)?;
            Ok(pipeline::ResolvedPipelineNode {
                effective_name: imported.effective_display_name(),
                proxy: imported.proxy,
            })
        };
        let mut js_runner = |code: &str, value: serde_yaml::Value, step_id: &str| {
            let input = if redact_js_input {
                redact_yaml_value(&value)
            } else {
                value
            };
            let step = crate::script::transform(id, profile_name, &input, vec![code.to_owned()])
                .map_err(|error| {
                    // A JavaScript exception may contain credentials read from its input.
                    if redact_js_input {
                        error
                    } else {
                        AppError::new(
                            error.code,
                            format!("JavaScript failed in pipeline step '{step_id}'"),
                        )
                    }
                })?;
            logs.extend(step.logs);
            serde_yaml::from_str::<serde_yaml::Value>(&step.yaml).map_err(storage_error)
        };
        let mut ctx = pipeline::PipelineCompileContext::new(&mut js_runner)
            .with_scripts_root(scripts_root)
            .with_node_resolver(&node_resolver)
            .with_uri_parser(&uri_parser);
        if let Some(registry) = managed_registry {
            ctx = ctx.with_managed_registry(registry);
        }
        let output = pipeline::apply_pipeline_with_context(source, pipeline_cfg, &mut ctx)?;
        Ok((output.value, logs, output.warnings))
    }

    /// Execute Global Pipeline followed by Profile Pipeline sharing a single
    /// [`pipeline::ManagedProxyRegistry`] so a `node-id` referenced in both stages
    /// updates one single runtime proxy while keeping `inline`/`uri` step-ids scoped
    /// per pipeline file.
    pub(crate) fn apply_global_and_profile_pipelines(
        &self,
        id: &ProfileId,
        profile_name: &str,
        source: &serde_yaml::Value,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        redact_js_input: bool,
    ) -> Result<
        (
            serde_yaml::Value,
            Vec<String>,
            Vec<pipeline::PipelineWarning>,
        ),
        AppError,
    > {
        let (value, logs, warnings, _) = self.apply_global_and_profile_pipelines_with_registry(
            id,
            profile_name,
            source,
            global_merge,
            profile_merge,
            redact_js_input,
        )?;
        Ok((value, logs, warnings))
    }

    pub(crate) fn apply_global_and_profile_pipelines_with_registry(
        &self,
        id: &ProfileId,
        profile_name: &str,
        source: &serde_yaml::Value,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        redact_js_input: bool,
    ) -> Result<
        (
            serde_yaml::Value,
            Vec<String>,
            Vec<pipeline::PipelineWarning>,
            pipeline::ManagedProxyRegistry,
        ),
        AppError,
    > {
        let paths = self.paths();
        let global_root = paths.profiles_dir();
        let mut registry = pipeline::ManagedProxyRegistry::default();
        let (after_global, mut logs, mut warnings) = self.apply_pipeline_with_boa(
            id,
            profile_name,
            source,
            global_merge,
            Some(&global_root),
            redact_js_input,
            Some(&mut registry),
        )?;
        // The global stage just validated this exact graph. Disabled steps still
        // need schema validation, but cannot change the value or registry.
        if !profile_merge.steps.iter().any(|step| step.enabled) {
            profile_merge.validate()?;
            return Ok((after_global, logs, warnings, registry));
        }
        let profile_root = paths.profile_dir(id.as_str());
        let (value, profile_logs, profile_warnings) = self.apply_pipeline_with_boa(
            id,
            profile_name,
            &after_global,
            profile_merge,
            Some(&profile_root),
            redact_js_input,
            Some(&mut registry),
        )?;
        logs.extend(profile_logs);
        warnings.extend(profile_warnings);
        Ok((value, logs, warnings, registry))
    }

    /// Parse raw `proxies[]` mappings from `profiles/<id>/source.yaml` for
    /// isolated exit-IP probing.
    pub(crate) fn source_proxies_for_probe(
        &self,
        id: &ProfileId,
    ) -> Result<(Vec<serde_yaml::Mapping>, HashSet<String>), AppError> {
        let raw_yaml = self.yaml(id)?;
        let cleaned = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(&raw_yaml);
        let root: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("profile '{}' has invalid YAML: {error}", id.as_str()),
            )
        })?;
        Ok((
            extract_yaml_proxy_mappings(&root),
            extract_yaml_proxy_group_names(&root),
        ))
    }

    /// Compile `id` with global/profile pipelines (and published JS scripts if enabled)
    /// and return [`CompiledProbeProxies`] for resolving active `dialer-proxy` chains
    /// during ephemeral exit-IP probing.
    pub(crate) fn compiled_proxies_for_probe(
        &self,
        id: &ProfileId,
    ) -> Result<CompiledProbeProxies, AppError> {
        let profile = &self.manifest.profiles[self.profile_index(id)?];
        let source = self.yaml(id)?;
        let cleaned = source.strip_prefix('\u{FEFF}').unwrap_or(&source);
        let parsed: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(storage_error)?;
        let profile_merge = self.profile_merge(id);
        let (after_pipelines, _, _, registry) = self
            .apply_global_and_profile_pipelines_with_registry(
                id,
                &profile.name,
                &parsed,
                &self.merge,
                &profile_merge,
                false,
            )?;
        let has_scripts = self.effective_published_script(None)?.is_some()
            || self.effective_published_script(Some(id))?.is_some();
        let final_value = if has_scripts {
            self.effective_value(id)?
        } else {
            after_pipelines
        };
        let mappings = extract_yaml_proxy_mappings(&final_value);
        let proxies = crate::mihomo::probe::index_proxies_by_name(&mappings)?;
        let groups = extract_yaml_proxy_group_names(&final_value);
        Ok(CompiledProbeProxies {
            proxies,
            registry,
            groups,
        })
    }

    /// 判断全局处理链（Global Pipeline）是否处于启用状态。
    pub fn global_merge_enabled(&self) -> bool {
        self.manifest
            .global_pipeline_enabled
            .unwrap_or(!self.merge_draft.steps.is_empty())
    }

    /// 返回清单中显式记录的全局处理链启用覆盖值（`None` 表示尚未显式切换，按草稿非空默认生效）。
    pub fn global_merge_enabled_override(&self) -> Option<bool> {
        self.manifest.global_pipeline_enabled
    }

    fn sync_effective_global_merge(&mut self) {
        self.merge = if self.global_merge_enabled() {
            self.merge_draft.clone()
        } else {
            PipelineConfig::default()
        };
    }

    /// 设置或清除清单中的全局处理链启用覆盖值；禁用时保留磁盘上的 `global-pipeline.yaml` 草稿但编译跳过。
    pub fn set_merge_enabled_override(&mut self, enabled: Option<bool>) -> Result<(), AppError> {
        for profile in self.list() {
            self.protect_compilation(&profile.id)?;
        }
        let previous_flag = self.manifest.global_pipeline_enabled;
        let previous_effective = self.merge.clone();
        self.manifest.global_pipeline_enabled = enabled;
        self.sync_effective_global_merge();
        if let Err(error) = self.save_manifest() {
            self.manifest.global_pipeline_enabled = previous_flag;
            self.merge = previous_effective;
            return Err(error);
        }
        Ok(())
    }

    /// 独立切换全局处理链启用状态；禁用时保留磁盘上的 `global-pipeline.yaml` 草稿但编译跳过。
    pub fn set_merge_enabled(&mut self, enabled: bool) -> Result<(), AppError> {
        self.set_merge_enabled_override(Some(enabled))
    }

    /// 供界面编辑的全局处理链 YAML 文本（始终返回磁盘原样草稿，100% 保留 `# 注释`）。
    pub fn merge_yaml(&self) -> Result<String, AppError> {
        if let Some(raw) = &self.merge_raw {
            return Ok(raw.clone());
        }
        if self.merge_draft.steps.is_empty() {
            return Ok(EMPTY_PIPELINE_YAML.to_owned());
        }
        pipeline::serialize_pipeline_yaml(&self.merge_draft)
    }

    /// 解析并校验全局处理链 YAML（`pipeline.yaml` v1 或原生 Clash 覆写），原样原子写入磁盘；失败时保持原配置。
    pub fn set_merge_yaml(&mut self, yaml: &str) -> Result<(), AppError> {
        let (pipeline_cfg, verbatim) = parse_pipeline_or_clash_yaml(yaml)?;
        for profile in self.list() {
            self.protect_compilation(&profile.id)?;
        }
        let path = self.paths().global_pipeline_file();
        let previous_draft = std::mem::replace(&mut self.merge_draft, pipeline_cfg);
        let previous_raw = self.merge_raw.clone();
        let previous_effective = self.merge.clone();
        self.merge_raw = Some(verbatim.clone());
        self.sync_effective_global_merge();
        let write_result = DataPaths::ensure_private_dir(&self.paths().profiles_dir())
            .and_then(|()| atomic_write_private(&path, verbatim.as_bytes()));
        if let Err(error) = write_result {
            self.merge_draft = previous_draft;
            self.merge_raw = previous_raw;
            self.merge = previous_effective;
            return Err(storage_error(error));
        }
        Ok(())
    }

    /// 读取单个配置的生效中专属处理链（Profile Pipeline）；未配置或已禁用时返回空 `PipelineConfig`。
    pub fn profile_merge(&self, id: &ProfileId) -> PipelineConfig {
        self.profile_merges
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    /// 读取单个配置保存在磁盘上的专属处理链草稿（不受启用开关影响）。
    pub fn profile_merge_draft(&self, id: &ProfileId) -> PipelineConfig {
        self.profile_merge_drafts
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    /// 判断单个配置是否启用了专属处理链（Profile Pipeline）。
    pub fn profile_merge_enabled(&self, id: &ProfileId) -> bool {
        self.manifest
            .profile_pipeline_enabled
            .get(id.as_str())
            .copied()
            .unwrap_or_else(|| {
                self.profile_merge_drafts
                    .get(id.as_str())
                    .is_some_and(|cfg| !cfg.steps.is_empty())
            })
    }

    /// 返回清单中显式记录的单配置处理链启用覆盖值（`None` 表示尚未显式切换）。
    pub fn profile_merge_enabled_override(&self, id: &ProfileId) -> Option<bool> {
        self.manifest
            .profile_pipeline_enabled
            .get(id.as_str())
            .copied()
    }

    fn sync_effective_profile_merge(&mut self, id: &ProfileId) {
        let key = id.as_str();
        if self.profile_merge_enabled(id)
            && let Some(draft) = self.profile_merge_drafts.get(key)
            && !draft.steps.is_empty()
        {
            self.profile_merges.insert(key.to_owned(), draft.clone());
        } else {
            self.profile_merges.remove(key);
        }
    }

    /// 设置或清除清单中单个配置专属处理链的启用覆盖值；禁用时保留磁盘草稿但编译跳过。
    pub fn set_profile_merge_enabled_override(
        &mut self,
        id: &ProfileId,
        enabled: Option<bool>,
    ) -> Result<(), AppError> {
        self.require_profile(id)?;
        self.protect_compilation(id)?;
        let key = id.as_str().to_owned();
        let previous_flag = match enabled {
            Some(flag) => self
                .manifest
                .profile_pipeline_enabled
                .insert(key.clone(), flag),
            None => self.manifest.profile_pipeline_enabled.remove(&key),
        };
        let previous_effective = self.profile_merges.get(&key).cloned();
        self.sync_effective_profile_merge(id);
        if let Err(error) = self.save_manifest() {
            match previous_flag {
                Some(prev) => {
                    self.manifest
                        .profile_pipeline_enabled
                        .insert(key.clone(), prev);
                }
                None => {
                    self.manifest.profile_pipeline_enabled.remove(&key);
                }
            }
            match previous_effective {
                Some(prev) => {
                    self.profile_merges.insert(key, prev);
                }
                None => {
                    self.profile_merges.remove(&key);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// 独立切换单个配置专属处理链的启用状态；禁用时保留磁盘上的 YAML 草稿但编译跳过。
    pub fn set_profile_merge_enabled(
        &mut self,
        id: &ProfileId,
        enabled: bool,
    ) -> Result<(), AppError> {
        self.set_profile_merge_enabled_override(id, Some(enabled))
    }

    /// 读取单个配置的专属处理链（Profile Pipeline）YAML 文本（始终返回磁盘原样草稿，100% 保留 `# 注释`）。
    pub fn profile_merge_yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        self.require_profile(id)?;
        if let Some(raw) = self.profile_merge_raws.get(id.as_str()) {
            return Ok(raw.clone());
        }
        let draft = self.profile_merge_draft(id);
        if draft.steps.is_empty() {
            return Ok(EMPTY_PIPELINE_YAML.to_owned());
        }
        pipeline::serialize_pipeline_yaml(&draft)
    }

    /// 校验并原子持久化单个配置的专属处理链（Profile Pipeline）；空且无注释时清理磁盘文件。
    pub fn set_profile_merge(
        &mut self,
        id: &ProfileId,
        pipeline_cfg: PipelineConfig,
    ) -> Result<(), AppError> {
        let verbatim = if pipeline_cfg.steps.is_empty() {
            EMPTY_PIPELINE_YAML.to_owned()
        } else {
            pipeline::serialize_pipeline_yaml(&pipeline_cfg)?
        };
        self.set_profile_pipeline_inner(id, pipeline_cfg, verbatim)
    }

    /// 解析 YAML 并原样持久化单个配置的专属处理链（Profile Pipeline）。
    pub fn set_profile_merge_yaml(&mut self, id: &ProfileId, yaml: &str) -> Result<(), AppError> {
        let (pipeline_cfg, verbatim) = parse_pipeline_or_clash_yaml(yaml)?;
        self.set_profile_pipeline_inner(id, pipeline_cfg, verbatim)
    }

    fn set_profile_pipeline_inner(
        &mut self,
        id: &ProfileId,
        pipeline_cfg: PipelineConfig,
        verbatim: String,
    ) -> Result<(), AppError> {
        self.require_profile(id)?;
        pipeline_cfg.validate()?;
        self.protect_compilation(id)?;
        let path = self.profile_merge_path(id);
        let key = id.as_str().to_owned();
        let has_comments = verbatim.contains('#');
        if pipeline_cfg.steps.is_empty() && !has_comments {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(storage_error(error)),
            }
            self.profile_merge_drafts.remove(&key);
            self.profile_merge_raws.remove(&key);
            self.sync_effective_profile_merge(id);
            return Ok(());
        }
        DataPaths::ensure_private_dir(&self.paths().profile_dir(id.as_str()))
            .map_err(storage_error)?;
        let previous_draft = if pipeline_cfg.steps.is_empty() {
            self.profile_merge_drafts.remove(&key)
        } else {
            self.profile_merge_drafts.insert(key.clone(), pipeline_cfg)
        };
        let previous_raw = self
            .profile_merge_raws
            .insert(key.clone(), verbatim.clone());
        let previous_effective = self.profile_merges.get(&key).cloned();
        self.sync_effective_profile_merge(id);
        if let Err(error) = atomic_write_private(&path, verbatim.as_bytes()) {
            match previous_draft {
                Some(prev) => {
                    self.profile_merge_drafts.insert(key.clone(), prev);
                }
                None => {
                    self.profile_merge_drafts.remove(&key);
                }
            }
            match previous_raw {
                Some(prev) => {
                    self.profile_merge_raws.insert(key.clone(), prev);
                }
                None => {
                    self.profile_merge_raws.remove(&key);
                }
            }
            match previous_effective {
                Some(prev) => {
                    self.profile_merges.insert(key, prev);
                }
                None => {
                    self.profile_merges.remove(&key);
                }
            }
            return Err(storage_error(error));
        }
        Ok(())
    }

    /// 源配置 → 全局覆写 → 配置覆写 → 全局脚本 → 配置脚本 → 网络/系统注入，供界面预览。
    pub fn merged_yaml(&self, id: &ProfileId) -> Result<String, AppError> {
        let value = self.effective_value(id)?;
        serde_yaml::to_string(&value).map_err(storage_error)
    }

    /// 预览候选 Global Merge 草稿（始终按启用状态模拟候选草稿，同时尊重目标配置当前的 Profile Merge 启用状态，不落盘）。
    pub fn preview_merge(&self, id: &ProfileId, yaml: &str) -> Result<String, AppError> {
        let merge = parse_merge_yaml(yaml)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &self.yaml(id)?,
                &merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0;
        let value = self.apply_network(compiled)?;
        serde_yaml::to_string(&value).map_err(storage_error)
    }

    /// 预览将候选 Profile Merge 应用到单个配置后的完整合并结果（不落盘）。
    pub fn preview_profile_merge(&self, id: &ProfileId, yaml: &str) -> Result<String, AppError> {
        Ok(self.preview_profile_merge_compiled(id, yaml)?.1)
    }

    /// 预览候选 Profile Merge 草稿（始终按启用状态模拟候选草稿，同时尊重当前 Global Merge 启用状态）：
    /// 返回（脚本执行后/系统注入前的值，含网络与系统注入的最终 YAML）。
    pub(crate) fn preview_profile_merge_compiled(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<(serde_yaml::Value, String), AppError> {
        self.require_profile(id)?;
        let profile_merge = parse_merge_yaml(yaml)?;
        let post_script = self
            .compile_ephemeral_with_warnings_inner(
                id,
                &self.yaml(id)?,
                &self.merge,
                &profile_merge,
                None,
                false,
            )?
            .0;
        let value = self.apply_network(post_script.clone())?;
        let rendered = serde_yaml::to_string(&value).map_err(storage_error)?;
        Ok((post_script, rendered))
    }

    /// 计算脚本执行前的合并结果（Subscription Source → Global Pipeline → candidate Profile Pipeline）。
    pub(crate) fn preview_profile_merge_pre_script(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<serde_yaml::Value, AppError> {
        let profile = &self.manifest.profiles[self.profile_index(id)?];
        let profile_pipeline = parse_merge_yaml(yaml)?;
        let source: serde_yaml::Value =
            serde_yaml::from_str(&self.yaml(id)?).map_err(storage_error)?;
        let (after_profile, _, _) = self.apply_global_and_profile_pipelines(
            id,
            &profile.name,
            &source,
            &self.merge,
            &profile_pipeline,
            false,
        )?;
        Ok(after_profile)
    }

    /// Enforce agent-connection restrictions on Global Pipeline mutations:
    /// blocks `op: js` changes, enforces the 12-key `AGENT_ALLOWED_PIPELINE_KEYS` allowlist
    /// (excluding removed `global-client-fingerprint`), enforces reserved-key checks, and verifies
    /// effective network/listener/DNS/TUN/inbound fields do not change for any profile.
    pub fn validate_agent_merge_update(&self, yaml: &str) -> Result<(), AppError> {
        let next_pipeline = parse_merge_yaml(yaml)?;
        self.validate_agent_global_pipeline_config(&next_pipeline, "agent pipeline write")
    }

    pub(crate) fn validate_agent_global_pipeline_config(
        &self,
        next_pipeline: &PipelineConfig,
        action: &str,
    ) -> Result<(), AppError> {
        pipeline::validate_agent_pipeline_update(&self.merge_draft, next_pipeline)?;
        for profile in self.list() {
            let current_value = self.effective_value_ephemeral(&profile.id)?;
            let profile_merge = self.profile_merge(&profile.id);
            let next_value = self.apply_network(
                self.compile_ephemeral_with_warnings_inner(
                    &profile.id,
                    &self.yaml(&profile.id)?,
                    next_pipeline,
                    &profile_merge,
                    None,
                    false,
                )?
                .0,
            )?;
            pipeline::ensure_no_dangerous_inbound_keys_mutated(
                &current_value,
                &next_value,
                action,
                &profile.name,
            )?;
            pipeline::ensure_protected_network_keys_unchanged(
                &current_value,
                &next_value,
                action,
                &profile.name,
            )?;
        }
        Ok(())
    }

    /// Enforce agent-connection restrictions on per-profile `Profile Pipeline` mutations
    /// (including Agent `PinConnectionRule`, `PreviewPinConnectionRule`, MCP pipeline tools,
    /// and undo): enforces the 12-key raw YAML allowlist, and verifies that
    /// effective protected network/listener/DNS/TUN/inbound fields do not change even when
    /// JS scripts are enabled.
    pub fn validate_agent_profile_merge_update(
        &self,
        id: &ProfileId,
        yaml: &str,
        action: &str,
    ) -> Result<(), AppError> {
        let next_pipeline = parse_merge_yaml(yaml)?;
        self.validate_agent_profile_pipeline_config(id, &next_pipeline, action)
    }

    pub(crate) fn validate_agent_profile_pipeline_config(
        &self,
        id: &ProfileId,
        next_pipeline: &PipelineConfig,
        action: &str,
    ) -> Result<(), AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let current_pipeline = self.profile_merge_draft(id);
        pipeline::validate_agent_pipeline_update(&current_pipeline, next_pipeline)?;
        let current_value = self.effective_value_ephemeral(id)?;
        let next_value = self.apply_network(
            self.compile_ephemeral_with_warnings_inner(
                id,
                &self.yaml(id)?,
                &self.merge,
                next_pipeline,
                None,
                false,
            )?
            .0,
        )?;
        pipeline::ensure_no_dangerous_inbound_keys_mutated(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        pipeline::ensure_protected_network_keys_unchanged(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        Ok(())
    }

    pub(crate) fn validate_agent_global_pipeline_toggle(
        &self,
        effective_next: &PipelineConfig,
        action: &str,
    ) -> Result<(), AppError> {
        if self.list().is_empty() {
            let synthetic_id = ProfileId::parse("global-validation")?;
            let baseline = parse_yaml_mapping(
                "mode: rule\nmixed-port: 7890\nproxies: []\nproxy-groups: []\nrules:\n  - MATCH,DIRECT\n",
            )?;
            let global_root = self.paths().profiles_dir();
            let (current_raw, _, _) = self.apply_pipeline_with_boa(
                &synthetic_id,
                "global-validation",
                &baseline,
                &self.merge,
                Some(&global_root),
                false,
                None,
            )?;
            let (next_raw, _, _) = self.apply_pipeline_with_boa(
                &synthetic_id,
                "global-validation",
                &baseline,
                effective_next,
                Some(&global_root),
                false,
                None,
            )?;
            let current_value = self.apply_network(current_raw)?;
            let next_value = self.apply_network(next_raw)?;
            pipeline::ensure_no_dangerous_inbound_keys_mutated(
                &current_value,
                &next_value,
                action,
                "global-validation",
            )?;
            pipeline::ensure_protected_network_keys_unchanged(
                &current_value,
                &next_value,
                action,
                "global-validation",
            )?;
            return Ok(());
        }
        for profile in self.list() {
            let current_value = self.effective_value_ephemeral(&profile.id)?;
            let profile_merge = self.profile_merge(&profile.id);
            let next_value = self.apply_network(
                self.compile_ephemeral_with_warnings_inner(
                    &profile.id,
                    &self.yaml(&profile.id)?,
                    effective_next,
                    &profile_merge,
                    None,
                    false,
                )?
                .0,
            )?;
            pipeline::ensure_no_dangerous_inbound_keys_mutated(
                &current_value,
                &next_value,
                action,
                &profile.name,
            )?;
            pipeline::ensure_protected_network_keys_unchanged(
                &current_value,
                &next_value,
                action,
                &profile.name,
            )?;
        }
        Ok(())
    }

    pub(crate) fn validate_agent_profile_pipeline_toggle(
        &self,
        id: &ProfileId,
        effective_next: &PipelineConfig,
        action: &str,
    ) -> Result<(), AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let current_value = self.effective_value_ephemeral(id)?;
        let next_value = self.apply_network(
            self.compile_ephemeral_with_warnings_inner(
                id,
                &self.yaml(id)?,
                &self.merge,
                effective_next,
                None,
                false,
            )?
            .0,
        )?;
        pipeline::ensure_no_dangerous_inbound_keys_mutated(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        pipeline::ensure_protected_network_keys_unchanged(
            &current_value,
            &next_value,
            action,
            &profile.name,
        )?;
        Ok(())
    }

    /// Zero-write ephemeral warning inspection scoped strictly to the requested pipeline
    /// (`scope == None` inspects only the global pipeline stage; `scope == Some(id)` inspects
    /// only that profile's pipeline stage after the current global stage). Runs JS with
    /// redacted input so read-only inspection cannot exfiltrate credentials.
    pub(crate) fn pipeline_warnings_for_scope_ephemeral(
        &self,
        scope: Option<&ProfileId>,
        target_id: &ProfileId,
        candidate: &PipelineConfig,
    ) -> Result<Vec<pipeline::PipelineWarning>, AppError> {
        let profile = self
            .manifest
            .profiles
            .iter()
            .find(|p| &p.id == target_id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let source = parse_yaml_mapping(&self.yaml(target_id)?)?;
        let paths = self.paths();
        let global_root = paths.profiles_dir();
        let mut registry = pipeline::ManagedProxyRegistry::default();
        match scope {
            None => {
                let (_, _, warnings) = self.apply_pipeline_with_boa(
                    target_id,
                    &profile.name,
                    &source,
                    candidate,
                    Some(&global_root),
                    true,
                    Some(&mut registry),
                )?;
                Ok(warnings)
            }
            Some(scoped_id) => {
                if scoped_id != target_id {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Warning target must match the scoped profile",
                    ));
                }
                let (after_global, _, _) = self.apply_pipeline_with_boa(
                    target_id,
                    &profile.name,
                    &source,
                    &self.merge,
                    Some(&global_root),
                    true,
                    Some(&mut registry),
                )?;
                let profile_root = paths.profile_dir(target_id.as_str());
                let (_, _, profile_warnings) = self.apply_pipeline_with_boa(
                    target_id,
                    &profile.name,
                    &after_global,
                    candidate,
                    Some(&profile_root),
                    true,
                    Some(&mut registry),
                )?;
                Ok(profile_warnings)
            }
        }
    }

    /// Zero-write ephemeral preview of a candidate Global or Profile `PipelineConfig`,
    /// returning `(redacted_diff, compiled_effective_value, pipeline_warnings)`.
    pub(crate) fn preview_pipeline_diff_ephemeral(
        &self,
        scope: Option<&ProfileId>,
        target_id: &ProfileId,
        candidate: &PipelineConfig,
        secret: &str,
        extra_sensitive: &[&str],
    ) -> Result<
        (
            crate::domain::MergePreviewDiff,
            serde_yaml::Value,
            Vec<pipeline::PipelineWarning>,
        ),
        AppError,
    > {
        let current_value = self.effective_value_ephemeral(target_id)?;
        let source = self.yaml(target_id)?;
        let profile_pipeline_owned = self.profile_merge(target_id);
        let (global_cfg, profile_cfg) = match scope {
            None => (candidate, &profile_pipeline_owned),
            Some(scoped_id) => {
                if scoped_id != target_id {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Preview target must match the scoped profile",
                    ));
                }
                (&self.merge, candidate)
            }
        };
        let redact_js_input = candidate
            .steps
            .iter()
            .any(|step| step.enabled && matches!(step.op, PipelineOp::Js(_)));
        let (compiled, _logs, warnings) = self.compile_ephemeral_with_warnings_inner(
            target_id,
            &source,
            global_cfg,
            profile_cfg,
            None,
            redact_js_input,
        )?;
        let next_value = self.apply_network(compiled)?;
        let diff = build_redacted_merge_diff(
            target_id,
            &current_value,
            &next_value,
            secret,
            extra_sensitive,
            redact_js_input,
        );
        Ok((diff, next_value, warnings))
    }

    /// Enforce agent-connection restrictions on switching active profiles:
    /// blocks switching if the target profile would alter any protected network/controller/DNS/TUN field
    /// relative to the currently active compiled configuration.
    pub fn validate_agent_profile_switch(&self, target_id: &ProfileId) -> Result<(), AppError> {
        let target = self
            .list()
            .iter()
            .find(|p| &p.id == target_id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let target_value = self.effective_value(target_id)?;
        if let Some(current_id) = self.selected() {
            if current_id == target_id {
                return Ok(());
            }
            let current_value = self.effective_value(current_id)?;
            pipeline::ensure_protected_network_keys_unchanged(
                &current_value,
                &target_value,
                "agent profile switch",
                &target.name,
            )?;
        } else {
            let baseline = self.apply_network(serde_yaml::Value::Mapping(Default::default()))?;
            pipeline::ensure_protected_network_keys_unchanged(
                &baseline,
                &target_value,
                "agent profile switch",
                &target.name,
            )?;
        }
        Ok(())
    }

    /// Enforce agent-connection restrictions on refreshing remote subscription YAML:
    /// blocks committing fetched YAML if it would alter any protected network/controller/DNS/TUN field.
    pub fn validate_agent_profile_yaml_update(
        &self,
        id: &ProfileId,
        next_yaml: &str,
    ) -> Result<(), AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let current_value = self.effective_value(id)?;
        let profile_merge = self.profile_merge(id);
        let next_value = self.apply_network(
            self.compile(
                id,
                next_yaml,
                &self.merge,
                &profile_merge,
                CompileMode::MergePreview,
            )?
            .0,
        )?;
        pipeline::ensure_protected_network_keys_unchanged(
            &current_value,
            &next_value,
            "agent profile refresh",
            &profile.name,
        )
    }

    pub(crate) fn validate_agent_create_local_profile(
        &self,
        id: &ProfileId,
        name: &str,
        yaml: &str,
        activate: bool,
    ) -> Result<serde_yaml::Value, AppError> {
        let parsed = parse_yaml_mapping(yaml)?;
        ensure_no_dangerous_inbound_keys_present(&parsed, "agent local profile creation", name)?;
        let global_root = self.paths().profiles_dir();
        let (mut merged, _, _) = self.apply_pipeline_with_boa(
            id,
            name,
            &parsed,
            &self.merge,
            Some(&global_root),
            false,
            None,
        )?;
        if let Some(global_script) = self.script(None)?.active {
            let transformed = crate::script::transform(id, name, &merged, vec![global_script])?;
            merged = serde_yaml::from_str(&transformed.yaml).map_err(storage_error)?;
        }
        let compiled = self.apply_network(merged)?;
        let (empty_merged, _, _) = self.apply_pipeline_with_boa(
            id,
            name,
            &serde_yaml::Value::Mapping(Default::default()),
            &self.merge,
            Some(&global_root),
            false,
            None,
        )?;
        let baseline_after_network = self.apply_network(empty_merged)?;
        pipeline::ensure_no_dangerous_inbound_keys_mutated(
            &baseline_after_network,
            &compiled,
            "agent local profile creation",
            name,
        )?;
        if activate {
            let baseline = if let Some(current_id) = self.selected() {
                self.effective_value_ephemeral(current_id)?
            } else {
                self.apply_network(serde_yaml::Value::Mapping(Default::default()))?
            };
            pipeline::ensure_protected_network_keys_unchanged(
                &baseline,
                &compiled,
                "agent local profile activation",
                name,
            )?;
        }
        Ok(compiled)
    }

    pub(crate) fn validate_agent_profile_yaml_write(
        &self,
        id: &ProfileId,
        next_yaml: &str,
    ) -> Result<serde_yaml::Value, AppError> {
        let profile = self
            .list()
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
        let previous_raw = parse_yaml_mapping(&self.yaml(id)?)?;
        let next_raw = parse_yaml_mapping(next_yaml)?;
        pipeline::ensure_no_dangerous_inbound_keys_mutated(
            &previous_raw,
            &next_raw,
            "agent profile YAML update",
            &profile.name,
        )?;
        let before_effective = self.effective_value_ephemeral(id)?;
        let profile_merge = self.profile_merge(id);
        let after_effective = self.apply_network(
            self.compile_ephemeral(id, next_yaml, &self.merge, &profile_merge, None)?
                .0,
        )?;
        pipeline::ensure_no_dangerous_inbound_keys_mutated(
            &before_effective,
            &after_effective,
            "agent profile YAML update",
            &profile.name,
        )?;
        if self.selected() == Some(id) {
            pipeline::ensure_protected_network_keys_unchanged(
                &before_effective,
                &after_effective,
                "agent profile YAML update",
                &profile.name,
            )?;
        }
        Ok(after_effective)
    }

    pub(crate) fn validate_agent_script_write(
        &self,
        scope: Option<&ProfileId>,
        script: &str,
        enabled: bool,
    ) -> Result<Vec<(ProfileId, serde_yaml::Value, serde_yaml::Value)>, AppError> {
        if !script.trim().is_empty() {
            crate::script::validate_source(script)?;
        }
        let affected: Vec<Profile> = match scope {
            Some(target_id) => vec![
                self.list()
                    .iter()
                    .find(|p| &p.id == target_id)
                    .cloned()
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?,
            ],
            None => self.list().to_vec(),
        };
        if affected.is_empty() && !script.trim().is_empty() {
            let synthetic_id = ProfileId::parse("global-validation")?;
            let synthetic_yaml = parse_yaml_mapping("mode: rule\n")?;
            crate::script::transform(
                &synthetic_id,
                "global-validation",
                &synthetic_yaml,
                vec![script.to_owned()],
            )?;
            return Ok(Vec::new());
        }
        let action = if scope.is_some() {
            "agent profile script update"
        } else {
            "agent global script update"
        };
        let mut results = Vec::with_capacity(affected.len());
        for profile in &affected {
            let before_effective = self.effective_value_ephemeral(&profile.id)?;
            let source_yaml = self.yaml(&profile.id)?;
            let profile_merge = self.profile_merge(&profile.id);
            if !enabled && !script.trim().is_empty() {
                // Validate candidate draft syntax and sandbox execution before touching active state.
                self.compile_ephemeral(
                    &profile.id,
                    &source_yaml,
                    &self.merge,
                    &profile_merge,
                    Some((scope, Some(script))),
                )?;
            }
            let after_effective = self.apply_network(
                self.compile_ephemeral(
                    &profile.id,
                    &source_yaml,
                    &self.merge,
                    &profile_merge,
                    Some((scope, enabled.then_some(script))),
                )?
                .0,
            )?;
            pipeline::ensure_no_dangerous_inbound_keys_mutated(
                &before_effective,
                &after_effective,
                action,
                &profile.name,
            )?;
            if self.selected() == Some(&profile.id) {
                pipeline::ensure_protected_network_keys_unchanged(
                    &before_effective,
                    &after_effective,
                    action,
                    &profile.name,
                )?;
            }
            results.push((profile.id.clone(), before_effective, after_effective));
        }
        Ok(results)
    }

    /// Compute a redacted diff of only the top-level keys changed by a candidate merge YAML.
    /// Unchanged sections (such as `proxies` and `proxy-providers`) are never included, and any
    /// credential fields or provider URLs inside changed sections are recursively scrubbed.
    pub fn preview_merge_diff(
        &self,
        id: &ProfileId,
        yaml: &str,
        secret: &str,
        extra_sensitive: &[&str],
    ) -> Result<crate::domain::MergePreviewDiff, AppError> {
        let next_merge = parse_merge_yaml(yaml)?;
        self.preview_pipeline_diff_ephemeral(None, id, &next_merge, secret, extra_sensitive)
            .map(|(diff, _, _)| diff)
    }

    pub fn preview_profile_merge_diff(
        &self,
        id: &ProfileId,
        yaml: &str,
        secret: &str,
        extra_sensitive: &[&str],
    ) -> Result<crate::domain::MergePreviewDiff, AppError> {
        let next_profile_merge = parse_merge_yaml(yaml)?;
        self.preview_pipeline_diff_ephemeral(
            Some(id),
            id,
            &next_profile_merge,
            secret,
            extra_sensitive,
        )
        .map(|(diff, _, _)| diff)
    }

    /// Preserve the proxy-group order declared by the selected source and Merge config.
    pub fn proxy_group_order(&self) -> Result<Vec<String>, AppError> {
        Ok(self.proxy_snapshot_metadata()?.group_order)
    }

    /// Extract declared group ordering and Tailscale `exit-node` metadata from the active config.
    pub fn proxy_snapshot_metadata(&self) -> Result<ProxySnapshotMetadata, AppError> {
        let Some(id) = self.selected() else {
            return Ok(ProxySnapshotMetadata::default());
        };
        Ok(Self::metadata_from_value(self.effective_value(id)?))
    }

    fn metadata_from_value(value: serde_yaml::Value) -> ProxySnapshotMetadata {
        let group_order = value
            .get("proxy-groups")
            .and_then(serde_yaml::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("name").and_then(serde_yaml::Value::as_str))
            .map(str::to_owned)
            .collect();
        let tailscale_exit_nodes = tailscale_exit_node_map(&value);
        ProxySnapshotMetadata {
            group_order,
            tailscale_exit_nodes,
        }
    }

    /// Read Tailscale `exit-node` configuration for the running config, falling back to effective YAML.
    pub(crate) fn tailscale_exit_nodes(&self) -> std::collections::HashMap<String, bool> {
        if let Ok(bytes) = self.runtime_bytes()
            && let Ok(yaml) = serde_yaml::from_slice::<serde_yaml::Value>(&bytes)
        {
            return tailscale_exit_node_map(&yaml);
        }
        self.proxy_snapshot_metadata()
            .map(|meta| meta.tailscale_exit_nodes)
            .unwrap_or_default()
    }

    /// Preferred proxy group ordering for Auto Smart Failover in Rule mode:
    /// prioritizes the active profile's `MATCH,<target>` default route group (if any),
    /// followed by the declared `proxy-groups` order.
    pub fn primary_route_groups(&self) -> Vec<String> {
        let Some(id) = self.selected() else {
            return Vec::new();
        };
        let Ok(value) = self.effective_value(id) else {
            return Vec::new();
        };
        let mut order = Vec::new();
        if let Some(rules) = value.get("rules").and_then(serde_yaml::Value::as_sequence) {
            for item in rules {
                if let Some(line) = item.as_str() {
                    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                    if parts.len() >= 2
                        && parts[0].eq_ignore_ascii_case("MATCH")
                        && !parts[1].is_empty()
                    {
                        let target = parts[1].to_owned();
                        if !order.contains(&target) {
                            order.push(target);
                        }
                        break;
                    }
                }
            }
        }
        for name in value
            .get("proxy-groups")
            .and_then(serde_yaml::Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("name").and_then(serde_yaml::Value::as_str))
        {
            if !order.iter().any(|existing| existing == name) {
                order.push(name.to_owned());
            }
        }
        order
    }

    /// 合并后的配置写入独立候选文件,供无运行凭据时的内核校验使用。
    pub fn prepare_merge_candidate(&self, id: &ProfileId) -> Result<CandidateConfig, AppError> {
        self.require_profile(id)?;
        let yaml = self.merged_yaml(id)?;
        let compiled_dir = self.paths().compiled_dir();
        DataPaths::ensure_private_dir(&compiled_dir).map_err(storage_error)?;
        let path = compiled_dir.join(format!("{}.merge.yaml", id.as_str()));
        atomic_write_private(&path, yaml.as_bytes()).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    /// Subscription Source → Global Merge → Profile Merge → Global Script → Profile Script → System Inject / network overrides.
    pub(crate) fn effective_value(&self, id: &ProfileId) -> Result<serde_yaml::Value, AppError> {
        let source = self.yaml(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &source,
                &self.merge,
                &profile_merge,
                CompileMode::Runtime,
            )?
            .0;
        self.apply_network(compiled)
    }

    pub fn materialize_runtime(
        &self,
        id: &ProfileId,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<PathBuf, AppError> {
        let source = self.yaml(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile(
                id,
                &source,
                &self.merge,
                &profile_merge,
                CompileMode::Runtime,
            )?
            .0;
        let runtime = self.render_compiled_runtime(compiled, controller, secret)?;
        let paths = self.paths();
        paths.ensure_private_runtime_dir().map_err(storage_error)?;
        let path = paths.runtime_config_yaml();
        atomic_write_private(&path, runtime.as_bytes()).map_err(storage_error)?;
        Ok(path)
    }

    fn mixed_endpoint_from_value(value: &serde_yaml::Value) -> Result<ProxyEndpoint, AppError> {
        let port = value.get("mixed-port").and_then(serde_yaml::Value::as_u64)
            .and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0)
            .ok_or_else(|| AppError::new(ErrorCode::ValidationFailed,
                "unified system proxy requires a mixed-port; save a proxy port in Network settings"))?;
        ProxyEndpoint::new("127.0.0.1", port)
    }

    pub fn system_proxy_mixed_endpoint(&self, id: &ProfileId) -> Result<ProxyEndpoint, AppError> {
        Self::mixed_endpoint_from_value(&self.effective_value(id)?)
    }

    /// Read only listener ports when the running core has a committed configuration.
    pub(crate) fn listener_settings(
        &self,
        id: &ProfileId,
        running: bool,
    ) -> Result<ListenerSettings, AppError> {
        if running && let Some(bytes) = self.snapshot_runtime_artifact()? {
            return serde_yaml::from_slice(&bytes).map_err(storage_error);
        }
        serde_yaml::from_value(self.effective_value(id)?).map_err(storage_error)
    }

    pub fn system_proxy_endpoint(&self, id: &ProfileId) -> Result<ProxyEndpoint, AppError> {
        let value = self.effective_value(id)?;
        let mapping = value.as_mapping().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile YAML root must be a mapping",
            )
        })?;
        let port = ["mixed-port", "port"]
            .into_iter()
            .find_map(|key| {
                mapping
                    .get(serde_yaml::Value::String(key.into()))
                    .and_then(serde_yaml::Value::as_u64)
                    // Mihomo 语义：端口为 0 表示禁用该端口。mixed-port: 0 时
                    // 继续看 port；全部为 0 或无端口时给出明确错误，而不是
                    // 把 0 传给 ProxyEndpoint 产生误导性的校验错误。
                    .filter(|port| *port != 0)
            })
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "profile must define a non-zero mixed-port or port for system proxy",
                )
            })?;
        let port = u16::try_from(port).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile system proxy port is outside 1...65535",
            )
        })?;
        ProxyEndpoint::new("127.0.0.1", port)
    }

    pub fn system_proxy_socks_endpoint(
        &self,
        id: &ProfileId,
    ) -> Result<Option<ProxyEndpoint>, AppError> {
        let value = self.effective_value(id)?;
        let mapping = value.as_mapping().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "profile YAML root must be a mapping",
            )
        })?;
        let port = ["mixed-port", "socks-port"].into_iter().find_map(|key| {
            mapping
                .get(serde_yaml::Value::String(key.into()))
                .and_then(serde_yaml::Value::as_u64)
                // 同样跳过 0：mixed-port: 0 时回落到 socks-port。
                .filter(|port| *port != 0)
        });
        port.map(|port| {
            u16::try_from(port)
                .map_err(|_| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        "profile SOCKS proxy port is outside 1...65535",
                    )
                })
                .and_then(|port| ProxyEndpoint::new("127.0.0.1", port))
        })
        .transpose()
    }

    pub fn prepare_runtime_candidate(
        &self,
        id: &ProfileId,
        yaml: &str,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<CandidateConfig, AppError> {
        let name = &self.manifest.profiles[self.profile_index(id)?].name;
        self.prepare_runtime_candidate_with_name(id, name, yaml, controller, secret)
    }

    pub(crate) fn prepare_runtime_candidate_with_name(
        &self,
        id: &ProfileId,
        name: &str,
        yaml: &str,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<CandidateConfig, AppError> {
        // Pin the current name's artifact for rollback before compiling the proposed name.
        self.protect_compilation(id)?;
        let profile_merge = self.profile_merge(id);
        let compiled = self
            .compile_with_name(
                id,
                name,
                yaml,
                &self.merge,
                &profile_merge,
                CompileMode::Runtime,
            )?
            .0;
        let runtime = self.render_compiled_runtime(compiled, controller, secret)?;
        self.stage_runtime_candidate(id, runtime.as_bytes())
    }

    pub(crate) fn prepare_network_restart(
        &self,
        id: &ProfileId,
        settings: crate::domain::CoreNetworkSettings,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<CandidateConfig, AppError> {
        settings.validate()?;
        let mut preview = self.clone();
        preview.network = Some(settings);
        preview.prepare_runtime_candidate(id, &self.yaml(id)?, controller, secret)
    }

    pub(crate) fn stage_runtime_candidate(
        &self,
        id: &ProfileId,
        runtime: &[u8],
    ) -> Result<CandidateConfig, AppError> {
        let compiled_dir = self.paths().compiled_dir();
        DataPaths::ensure_private_dir(&compiled_dir).map_err(storage_error)?;
        let path = compiled_dir.join(format!("{}.runtime.yaml", id.as_str()));
        atomic_write_private(&path, runtime).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    /// Reads the current `runtime/runtime-config.yaml` bytes if present, returning `Ok(None)`
    /// when no runtime artifact has been materialized yet.
    pub fn snapshot_runtime_artifact(&self) -> Result<Option<Vec<u8>>, AppError> {
        match fs::read(self.runtime_config_path()) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(storage_error(error)),
        }
    }

    /// Atomically promotes a validated runtime candidate to `runtime/runtime-config.yaml`
    /// without re-running pipelines, scripts, or YAML serialization.
    pub fn commit_runtime_candidate(
        &self,
        candidate: CandidateConfig,
    ) -> Result<PathBuf, AppError> {
        let paths = self.paths();
        paths.ensure_private_runtime_dir().map_err(storage_error)?;
        let runtime_path = paths.runtime_config_yaml();
        // `prepare_runtime_candidate` already wrote the candidate via `atomic_write_private`
        // (`0600` + `sync_all`) under `runtime/compiled/`, so an in-place rename is O(1)
        // and atomic on Unix; fall back to `atomic_write_private` on platforms where
        // replacing an existing target via `rename` fails (e.g. Windows / cross-device).
        if fs::rename(candidate.path(), &runtime_path).is_ok() {
            return Ok(runtime_path);
        }
        let bytes = fs::read(candidate.path()).map_err(storage_error)?;
        atomic_write_private(&runtime_path, &bytes).map_err(storage_error)?;
        Ok(runtime_path)
    }

    /// Restores a previously snapshotted `runtime/runtime-config.yaml` artifact.
    /// Returns `Ok(Some(runtime_path))` when bytes were restored, or `Ok(None)`
    /// after removing any newly created runtime file when no prior artifact existed.
    pub fn restore_runtime_snapshot(
        &self,
        previous: Option<&[u8]>,
    ) -> Result<Option<PathBuf>, AppError> {
        let paths = self.paths();
        let runtime_path = paths.runtime_config_yaml();
        match previous {
            Some(bytes) => {
                paths.ensure_private_runtime_dir().map_err(storage_error)?;
                atomic_write_private(&runtime_path, bytes).map_err(storage_error)?;
                Ok(Some(runtime_path))
            }
            None => {
                match fs::remove_file(&runtime_path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(storage_error(error)),
                }
                Ok(None)
            }
        }
    }

    /// Renders an already-effective (post-`apply_network`) configuration into Mihomo runtime YAML
    /// for offline validation without re-applying network overrides or double-injecting Tailscale.
    pub(crate) fn render_compiled_runtime_yaml(
        &self,
        effective: &serde_yaml::Value,
        controller: SocketAddr,
        secret: &str,
    ) -> Result<String, AppError> {
        self.render_effective_runtime(effective, controller, secret)
    }

    pub fn prepare_candidate(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<CandidateConfig, AppError> {
        self.require_profile(id)?;
        validate_yaml(yaml)?;
        self.protect_compilation(id)?;
        let compiled_dir = self.paths().compiled_dir();
        DataPaths::ensure_private_dir(&compiled_dir).map_err(storage_error)?;
        let path = compiled_dir.join(format!("{}.yaml", id.as_str()));
        atomic_write_private(&path, yaml.as_bytes()).map_err(storage_error)?;
        Ok(CandidateConfig {
            id: id.clone(),
            path,
        })
    }

    pub fn commit_candidate(
        &mut self,
        candidate: CandidateConfig,
        now: i64,
    ) -> Result<(), AppError> {
        self.commit_candidate_with_snapshot(candidate, now, None)
            .map(|_| ())
    }

    pub(crate) fn commit_candidate_with_snapshot(
        &mut self,
        candidate: CandidateConfig,
        now: i64,
        subscription: Option<crate::domain::SubscriptionUsage>,
    ) -> Result<ProfileSourceSnapshot, AppError> {
        let yaml = fs::read_to_string(candidate.path()).map_err(storage_error)?;
        self.replace_yaml_with_snapshot(candidate.id(), &yaml, now, subscription)
    }

    fn collect_pool_lock_node_ids(
        &self,
        exclude_profile: Option<&ProfileId>,
    ) -> Result<HashSet<String>, AppError> {
        let mut used = HashSet::new();
        for profile in &self.manifest.profiles {
            if profile.is_composed() || exclude_profile == Some(&profile.id) {
                continue;
            }
            if let Ok(Some(lock)) = self.profile_lock(&profile.id) {
                used.extend(lock.node_ids.into_values());
            }
        }
        Ok(used)
    }

    fn build_profile_lock(
        &self,
        id: &ProfileId,
        is_composed: bool,
        old_source_bytes: Option<&[u8]>,
        old_lock_bytes: Option<&[u8]>,
        new_yaml: &str,
        now: i64,
    ) -> Result<lock::ProfileLock, AppError> {
        if is_composed {
            return Ok(lock::ProfileLock::for_source(new_yaml.as_bytes(), now));
        }

        let old_lock = old_lock_bytes
            .map(lock::parse_profile_lock_bytes)
            .transpose()?;
        self.build_profile_lock_from_parsed(
            id,
            false,
            old_source_bytes,
            old_lock.as_ref(),
            new_yaml,
            now,
        )
    }

    fn build_profile_lock_from_parsed(
        &self,
        id: &ProfileId,
        is_composed: bool,
        old_source_bytes: Option<&[u8]>,
        old_lock: Option<&lock::ProfileLock>,
        new_yaml: &str,
        now: i64,
    ) -> Result<lock::ProfileLock, AppError> {
        if is_composed {
            return Ok(lock::ProfileLock::for_source(new_yaml.as_bytes(), now));
        }

        let mut external_used = self.collect_pool_lock_node_ids(Some(id))?;
        external_used.extend(self.nodes.list().iter().map(|node| node.node_id.clone()));

        if old_source_bytes == Some(new_yaml.as_bytes())
            && let Some(prev_lock) = old_lock
            && prev_lock.source_sha256 == lock::sha256_hex(new_yaml.as_bytes())
            && extract_source_proxy_names(new_yaml).is_some_and(|names| {
                let mut seen = HashSet::with_capacity(names.len());
                names.len() == prev_lock.node_ids.len()
                    && names.iter().all(|name| {
                        seen.insert(name.as_str()) && prev_lock.node_ids.contains_key(name)
                    })
            })
            && prev_lock
                .node_ids
                .values()
                .all(|node_id| !external_used.contains(node_id))
        {
            return Ok(lock::ProfileLock::for_source_with_node_ids(
                new_yaml.as_bytes(),
                now,
                prev_lock.node_ids.clone(),
            ));
        }

        let old_source_str = old_source_bytes.and_then(|bytes| std::str::from_utf8(bytes).ok());
        let old_node_ids = old_lock.map(|lock| &lock.node_ids);
        let next_node_ids = lock::reconcile_subscription_node_ids(
            old_source_str,
            old_node_ids,
            new_yaml,
            &nodes::compute_proxy_content_fingerprint,
            &external_used,
        )?;
        if let Some(previous) = old_node_ids {
            self.protect_active_pipeline_nodes(id, previous, Some(&next_node_ids))?;
        }
        Ok(lock::ProfileLock::for_source_with_node_ids(
            new_yaml.as_bytes(),
            now,
            next_node_ids,
        ))
    }

    /// Unified transactional update for an existing profile's `source.yaml`, `lock.json`,
    /// optional `previous.yaml` rotation, and `profiles.json` manifest entry.
    ///
    /// - Reads `source.yaml` at most once (reusing its bytes as both `previous.yaml` content
    ///   and rollback backup when `rotate_previous` is `true`).
    /// - Never reads unrelated large files such as `runtime/runtime-config.yaml`.
    /// - Only snapshots `previous.yaml` when `rotate_previous` is `true`.
    /// - On failure at any step, restores only files actually mutated plus the in-memory
    ///   manifest record (without rewriting an untouched `profiles.json`).
    pub(crate) fn commit_profile_source_update(
        &mut self,
        id: &ProfileId,
        new_yaml: &str,
        now: i64,
        rotate_previous: bool,
        mutate_profile: impl FnOnce(&mut Profile),
    ) -> Result<usize, AppError> {
        self.commit_profile_source_update_with_snapshot(
            id,
            new_yaml,
            now,
            rotate_previous,
            mutate_profile,
        )
        .map(|(index, _)| index)
    }

    fn commit_profile_source_update_with_snapshot(
        &mut self,
        id: &ProfileId,
        new_yaml: &str,
        now: i64,
        rotate_previous: bool,
        mutate_profile: impl FnOnce(&mut Profile),
    ) -> Result<(usize, ProfileSourceSnapshot), AppError> {
        let index = self.profile_index(id)?;
        let paths = self.paths();
        let profile_dir = paths.profile_dir(id.as_str());
        let source_path = self.profile_path(id);
        let previous_path = self.snapshot_path(id);
        let lock_path = paths.profile_lock_file(id.as_str());

        let old_source_bytes = read_optional_bytes(&source_path)?;
        let should_rotate_previous = rotate_previous && old_source_bytes.is_some();
        let old_previous_bytes = if should_rotate_previous {
            read_optional_bytes(&previous_path)?
        } else {
            None
        };
        let old_lock_bytes = read_optional_bytes(&lock_path)?;
        let old_profile = self.manifest.profiles[index].clone();
        let new_lock = self.build_profile_lock(
            id,
            old_profile.is_composed(),
            old_source_bytes.as_deref(),
            old_lock_bytes.as_deref(),
            new_yaml,
            now,
        )?;

        let mut wrote_previous = false;
        let mut wrote_source = false;
        let mut wrote_lock = false;
        let mut manifest_mutated = false;

        let result = (|| -> Result<(), AppError> {
            DataPaths::ensure_private_dir(&profile_dir).map_err(storage_error)?;
            if should_rotate_previous && let Some(prev_content) = old_source_bytes.as_deref() {
                atomic_write_private(&previous_path, prev_content).map_err(storage_error)?;
                wrote_previous = true;
            }
            atomic_write_private(&source_path, new_yaml.as_bytes()).map_err(storage_error)?;
            wrote_source = true;
            lock::save_profile_lock(&lock_path, &new_lock)?;
            wrote_lock = true;
            mutate_profile(&mut self.manifest.profiles[index]);
            manifest_mutated = true;
            self.save_manifest()
        })();

        if let Err(mut error) = result {
            if manifest_mutated {
                self.manifest.profiles[index] = old_profile;
            }
            for (path, backup, changed) in [
                (&lock_path, old_lock_bytes.as_deref(), wrote_lock),
                (&source_path, old_source_bytes.as_deref(), wrote_source),
                (
                    &previous_path,
                    old_previous_bytes.as_deref(),
                    wrote_previous,
                ),
            ] {
                if changed && let Err(failure) = restore_optional_bytes(path, backup) {
                    write!(
                        error.message,
                        " (failed to restore {}: {})",
                        path.display(),
                        failure.message
                    )
                    .unwrap();
                }
            }
            return Err(error);
        }

        Ok((
            index,
            ProfileSourceSnapshot {
                profile: old_profile,
                source_bytes: old_source_bytes,
                lock_bytes: old_lock_bytes,
                previous_bytes: old_previous_bytes,
                rotated_previous: wrote_previous,
            },
        ))
    }

    /// Restores `source.yaml`, `lock.json`, optional rotated `previous.yaml`, and the
    /// manifest profile entry from a snapshot captured by a profile source transaction.
    ///
    /// Restores exact original bytes (including `lock.json` `node_ids`) without re-diffing
    /// against the failed update's lock or touching unrelated files.
    pub(crate) fn restore_profile_source_snapshot(
        &mut self,
        snapshot: &ProfileSourceSnapshot,
    ) -> Result<(), AppError> {
        let id = &snapshot.profile.id;
        let index = self.profile_index(id)?;
        let paths = self.paths();
        let source_path = self.profile_path(id);
        let lock_path = paths.profile_lock_file(id.as_str());
        let previous_path = self.snapshot_path(id);

        let mut first_error: Option<AppError> = None;
        let mut record = |res: Result<(), AppError>| {
            if let Err(err) = res
                && first_error.is_none()
            {
                first_error = Some(err);
            }
        };

        record(restore_optional_bytes(
            &lock_path,
            snapshot.lock_bytes.as_deref(),
        ));
        record(restore_optional_bytes(
            &source_path,
            snapshot.source_bytes.as_deref(),
        ));
        if snapshot.rotated_previous {
            record(restore_optional_bytes(
                &previous_path,
                snapshot.previous_bytes.as_deref(),
            ));
        }

        let current_profile = self.manifest.profiles[index].clone();
        self.manifest.profiles[index] = snapshot.profile.clone();
        if let Err(err) = self.save_manifest() {
            self.manifest.profiles[index] = current_profile;
            record(Err(err));
        }

        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    pub fn import(&mut self, profile: Profile, yaml: &str) -> Result<(), AppError> {
        validate_yaml(yaml)?;
        if self
            .manifest
            .profiles
            .iter()
            .any(|item| item.id == profile.id)
        {
            return Err(AppError::new(ErrorCode::Conflict, "profile already exists"));
        }
        next_run(&profile.update_policy, profile.updated_at)?;
        let new_lock = self.build_profile_lock(
            &profile.id,
            profile.is_composed(),
            None,
            None,
            yaml,
            profile.updated_at,
        )?;

        let paths = self.paths();
        let key = profile.id.as_str().to_owned();
        let profile_dir = paths.profile_dir(&key);
        // A leftover directory can contain a valid source and private scripts.
        // Never adopt or truncate it while importing a fresh ID.
        fs::create_dir(&profile_dir).map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("Profile directory '{key}' already exists. Choose a different ID."),
                )
            } else {
                storage_error(err)
            }
        })?;
        let created_at = profile.updated_at;

        let mut previous_merge_flag = None;
        let mut previous_script_flag = None;
        let mut manifest_mutated = false;

        let result = (|| -> Result<(), AppError> {
            DataPaths::ensure_private_dir(&profile_dir).map_err(storage_error)?;
            pipeline::ensure_pipeline_schema_file(&profile_dir)?;
            atomic_write_private(&self.profile_path(&profile.id), yaml.as_bytes())
                .map_err(storage_error)?;
            lock::save_profile_lock(&paths.profile_lock_file(profile.id.as_str()), &new_lock)?;

            previous_merge_flag = self.manifest.profile_pipeline_enabled.remove(&key);
            previous_script_flag = self.manifest.profile_script_enabled.remove(&key);
            self.manifest.profiles.push(profile);
            manifest_mutated = true;
            self.save_manifest()
        })();

        if let Err(mut error) = result {
            if manifest_mutated {
                self.manifest.profiles.pop();
                if let Some(prev) = previous_merge_flag {
                    self.manifest
                        .profile_pipeline_enabled
                        .insert(key.clone(), prev);
                }
                if let Some(prev) = previous_script_flag {
                    self.manifest
                        .profile_script_enabled
                        .insert(key.clone(), prev);
                }
            }
            if let Err(cleanup) = fs::remove_dir_all(&profile_dir) {
                write!(
                    error.message,
                    " (failed to clean up profile '{key}': {cleanup})"
                )
                .unwrap();
            }
            return Err(error);
        }

        self.profile_merges.remove(&key);
        self.profile_merge_drafts.remove(&key);
        self.profile_merge_raws.remove(&key);
        self.next_profile_instance = self.next_profile_instance.saturating_add(1);
        self.profile_instances
            .insert(key, (self.next_profile_instance, created_at));
        Ok(())
    }

    pub fn replace_yaml(&mut self, id: &ProfileId, yaml: &str, now: i64) -> Result<(), AppError> {
        self.replace_yaml_with_snapshot(id, yaml, now, None)
            .map(|_| ())
    }

    pub(crate) fn replace_yaml_with_snapshot(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        now: i64,
        subscription: Option<crate::domain::SubscriptionUsage>,
    ) -> Result<ProfileSourceSnapshot, AppError> {
        validate_yaml(yaml)?;
        let index = self.profile_index(id)?;
        let next_update_at = next_run(&self.manifest.profiles[index].update_policy, now)?;
        let (_, snapshot) =
            self.commit_profile_source_update_with_snapshot(id, yaml, now, true, |profile| {
                // Local YAML edits keep the last sample. A refresh replaces it,
                // including when the server has stopped reporting usage.
                if let Some(usage) = subscription {
                    profile.subscription = usage;
                }
                profile.updated_at = now;
                profile.next_update_at = next_update_at;
                profile.consecutive_failures = 0;
                profile.last_error = None;
            })?;
        Ok(snapshot)
    }

    pub fn rollback_to_last_good(&mut self, id: &ProfileId, now: i64) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        let snapshot = fs::read_to_string(self.snapshot_path(id)).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                AppError::new(ErrorCode::NotFound, "last good profile snapshot not found")
            } else {
                storage_error(error)
            }
        })?;
        validate_yaml(&snapshot)?;
        let next_update_at = next_run(&self.manifest.profiles[index].update_policy, now)?;
        self.commit_profile_source_update(id, &snapshot, now, false, |profile| {
            profile.updated_at = now;
            profile.next_update_at = next_update_at;
        })?;
        Ok(())
    }

    pub fn select(&mut self, id: &ProfileId) -> Result<(), AppError> {
        self.require_profile(id)?;
        let previous = self.manifest.selected.replace(id.clone());
        if let Err(error) = self.save_manifest() {
            self.manifest.selected = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn clear_selection(&mut self) -> Result<(), AppError> {
        let previous = self.manifest.selected.take();
        if let Err(error) = self.save_manifest() {
            self.manifest.selected = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn delete(&mut self, id: &ProfileId) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        if self.selected() != Some(id)
            && !self.manifest.profiles[index].is_composed()
            && self
                .active_pipeline_nodes()
                .any(|(_, policy)| policy == pipeline::OnMissing::Error)
            && let Some(lock) = self.profile_lock(id)?
        {
            self.protect_active_pipeline_nodes(id, &lock.node_ids, None)?;
        }
        let profile = self.manifest.profiles.remove(index);
        let previous_selected = self.manifest.selected.clone();
        let previous_merge_flag = self.manifest.profile_pipeline_enabled.remove(id.as_str());
        let previous_script_flag = self.manifest.profile_script_enabled.remove(id.as_str());
        if self.manifest.selected.as_ref() == Some(id) {
            self.manifest.selected = None;
        }
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles.insert(index, profile);
            self.manifest.selected = previous_selected;
            if let Some(prev) = previous_merge_flag {
                self.manifest
                    .profile_pipeline_enabled
                    .insert(id.as_str().to_owned(), prev);
            }
            if let Some(prev) = previous_script_flag {
                self.manifest
                    .profile_script_enabled
                    .insert(id.as_str().to_owned(), prev);
            }
            return Err(error);
        }
        self.profile_merges.remove(id.as_str());
        self.profile_merge_drafts.remove(id.as_str());
        self.profile_merge_raws.remove(id.as_str());
        self.profile_instances.remove(id.as_str());
        let paths = self.paths();
        let _ = fs::remove_dir_all(paths.profile_dir(id.as_str()));
        let _ = fs::remove_dir_all(paths.compiled_profile_dir(id.as_str()));
        Ok(())
    }

    pub fn due_updates(&self, now: i64) -> Vec<&Profile> {
        self.manifest
            .profiles
            .iter()
            .filter(|profile| profile.next_update_at.is_some_and(|due| due <= now))
            .collect()
    }

    pub fn mark_update_failed(
        &mut self,
        id: &ProfileId,
        now: i64,
        error: &AppError,
    ) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        if !matches!(
            self.manifest.profiles[index].source,
            ProfileSource::Remote { .. }
        ) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "local profiles do not have subscription update failures",
            ));
        }
        let previous = self.manifest.profiles[index].clone();
        let profile = &mut self.manifest.profiles[index];
        profile.consecutive_failures = profile.consecutive_failures.saturating_add(1);
        profile.last_error = Some(error.message.clone());
        profile.next_update_at = match profile.update_policy {
            UpdatePolicy::Manual => None,
            UpdatePolicy::Interval { seconds } => {
                let delay = if error.code == ErrorCode::ValidationFailed {
                    i64::try_from(seconds).unwrap_or(3_600).max(3_600)
                } else {
                    let shift = profile.consecutive_failures.saturating_sub(1).min(6);
                    60_i64.saturating_mul(1_i64 << shift).min(3_600)
                };
                Some(now.checked_add(delay).ok_or_else(|| {
                    AppError::new(ErrorCode::InvalidInput, "update retry time overflowed")
                })?)
            }
        };
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn set_update_policy(
        &mut self,
        id: &ProfileId,
        update_policy: UpdatePolicy,
        now: i64,
    ) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        if !matches!(
            self.manifest.profiles[index].source,
            ProfileSource::Remote { .. }
        ) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "only remote profiles have an update policy",
            ));
        }
        let next_update_at = next_run(&update_policy, now)?;
        let previous = self.manifest.profiles[index].clone();
        let profile = &mut self.manifest.profiles[index];
        profile.update_policy = update_policy;
        profile.next_update_at = next_update_at;
        profile.consecutive_failures = 0;
        profile.last_error = None;
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(error);
        }
        Ok(())
    }

    fn require_profile(&self, id: &ProfileId) -> Result<(), AppError> {
        self.profile_index(id).map(|_| ())
    }

    fn profile_index(&self, id: &ProfileId) -> Result<usize, AppError> {
        self.manifest
            .profiles
            .iter()
            .position(|profile| &profile.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))
    }

    fn profile_path(&self, id: &ProfileId) -> PathBuf {
        self.paths().profile_source_file(id.as_str())
    }

    fn snapshot_path(&self, id: &ProfileId) -> PathBuf {
        self.paths().profile_previous_file(id.as_str())
    }

    fn profile_merge_path(&self, id: &ProfileId) -> PathBuf {
        self.paths().profile_pipeline_file(id.as_str())
    }

    pub fn move_profile(&mut self, id: &ProfileId, up: bool) -> Result<(), AppError> {
        let index = self
            .manifest
            .profiles
            .iter()
            .position(|profile| profile.id == *id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))?;
        let target = if up {
            index.saturating_sub(1)
        } else {
            (index + 1).min(self.manifest.profiles.len() - 1)
        };
        if index == target {
            return Ok(());
        }
        self.manifest.profiles.swap(index, target);
        if let Err(error) = self.save_manifest() {
            self.manifest.profiles.swap(index, target);
            return Err(error);
        }
        Ok(())
    }

    fn save_manifest(&self) -> Result<(), AppError> {
        let paths = self.paths();
        DataPaths::ensure_private_dir(&paths.profiles_dir()).map_err(storage_error)?;
        let bytes = serde_json::to_vec_pretty(&self.manifest).map_err(storage_error)?;
        atomic_write_private(&paths.profiles_manifest_file(), &bytes).map_err(storage_error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateTrigger {
    Manual,
    Scheduled,
    Startup,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileUpdateJob {
    pub id: ProfileId,
    pub url: String,
    pub trigger: UpdateTrigger,
    pub user_agent: Option<String>,
}

pub(crate) const PROFILE_UPDATE_IN_PROGRESS: &str = "profile update is already running";

#[derive(Default)]
pub struct UpdateScheduler {
    in_flight: HashSet<ProfileId>,
}

impl UpdateScheduler {
    pub fn claim_manual(
        &mut self,
        store: &FileProfileStore,
        id: &ProfileId,
    ) -> Result<ProfileUpdateJob, AppError> {
        let profile = store
            .list()
            .iter()
            .find(|profile| &profile.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "profile not found"))?;
        self.claim(profile, UpdateTrigger::Manual)
    }

    pub fn claim_due(
        &mut self,
        store: &FileProfileStore,
        now: i64,
        trigger: UpdateTrigger,
    ) -> Result<Vec<ProfileUpdateJob>, AppError> {
        if trigger == UpdateTrigger::Manual {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "manual updates must claim a specific profile",
            ));
        }
        let due = store
            .due_updates(now)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        due.iter()
            .map(|profile| self.claim(profile, trigger))
            .collect()
    }

    pub fn claim_due_available(
        &mut self,
        store: &FileProfileStore,
        now: i64,
        trigger: UpdateTrigger,
    ) -> Result<Vec<ProfileUpdateJob>, AppError> {
        if trigger == UpdateTrigger::Manual {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "manual updates must claim a specific profile",
            ));
        }
        let due = store
            .due_updates(now)
            .into_iter()
            .filter(|profile| !self.in_flight.contains(&profile.id))
            .cloned()
            .collect::<Vec<_>>();
        due.iter()
            .map(|profile| self.claim(profile, trigger))
            .collect()
    }

    pub fn finish(&mut self, id: &ProfileId) {
        self.in_flight.remove(id);
    }

    fn claim(
        &mut self,
        profile: &Profile,
        trigger: UpdateTrigger,
    ) -> Result<ProfileUpdateJob, AppError> {
        let ProfileSource::Remote { url } = &profile.source else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "only remote profiles can be updated",
            ));
        };
        if !self.in_flight.insert(profile.id.clone()) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                PROFILE_UPDATE_IN_PROGRESS,
            ));
        }
        Ok(ProfileUpdateJob {
            id: profile.id.clone(),
            url: url.clone(),
            trigger,
            user_agent: profile.user_agent.clone(),
        })
    }
}

#[derive(Debug)]
pub struct CandidateConfig {
    id: ProfileId,
    path: PathBuf,
}

impl CandidateConfig {
    pub fn id(&self) -> &ProfileId {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for CandidateConfig {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProfileSourceSnapshot {
    profile: Profile,
    source_bytes: Option<Vec<u8>>,
    lock_bytes: Option<Vec<u8>>,
    previous_bytes: Option<Vec<u8>>,
    rotated_previous: bool,
}

fn next_run(policy: &UpdatePolicy, now: i64) -> Result<Option<i64>, AppError> {
    match policy {
        UpdatePolicy::Manual => Ok(None),
        UpdatePolicy::Interval { seconds: 0 } => Err(AppError::new(
            ErrorCode::InvalidInput,
            "update interval must be greater than zero",
        )),
        UpdatePolicy::Interval { seconds } => {
            let seconds = i64::try_from(*seconds).map_err(|_| {
                AppError::new(ErrorCode::InvalidInput, "update interval is too large")
            })?;
            now.checked_add(seconds).map(Some).ok_or_else(|| {
                AppError::new(ErrorCode::InvalidInput, "next update time overflowed")
            })
        }
    }
}

pub(crate) fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, AppError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_error(error)),
    }
}

pub(crate) fn restore_optional_bytes(path: &Path, bytes: Option<&[u8]>) -> Result<(), AppError> {
    match bytes {
        Some(data) => {
            if let Some(parent) = path.parent() {
                DataPaths::ensure_private_dir(parent).map_err(storage_error)?;
            }
            atomic_write_private(path, data).map_err(storage_error)
        }
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(storage_error(error)),
        },
    }
}

#[derive(Deserialize)]
struct ManifestVersionHeader {
    version: u32,
}

fn unsupported_manifest_version_error(version: u32) -> AppError {
    AppError::new(
        ErrorCode::StorageFailed,
        format!(
            "unsupported profile manifest version: {version} (expected {MANIFEST_VERSION}); older manifests are not migrated automatically"
        ),
    )
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, AppError> {
    let header: ManifestVersionHeader = serde_json::from_slice(bytes)
        .map_err(|error| storage_error(format_serde_json_error("profiles.json", &error)))?;
    if header.version != MANIFEST_VERSION {
        return Err(unsupported_manifest_version_error(header.version));
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|error| {
        if error.to_string().starts_with("profile id ") {
            storage_error(format!(
                "profiles.json: invalid profile id at line {}, column {}",
                error.line(),
                error.column()
            ))
        } else {
            storage_error(format_serde_json_error("profiles.json", &error))
        }
    })?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn validate_manifest(manifest: &Manifest) -> Result<(), AppError> {
    if manifest.version != MANIFEST_VERSION {
        return Err(unsupported_manifest_version_error(manifest.version));
    }
    for (index, profile) in manifest.profiles.iter().enumerate() {
        if profile.name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                "invalid profile manifest: profile name is empty",
            ));
        }
        next_run(&profile.update_policy, profile.updated_at).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("invalid profile manifest: {}", error.message),
            )
        })?;
        if manifest.profiles[..index]
            .iter()
            .any(|other| other.id == profile.id)
        {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                "profile manifest contains duplicate ids",
            ));
        }
    }
    if let Some(selected) = &manifest.selected
        && !manifest
            .profiles
            .iter()
            .any(|profile| &profile.id == selected)
    {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            "selected profile does not exist in manifest",
        ));
    }
    Ok(())
}

fn validate_yaml(yaml: &str) -> Result<(), AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid YAML: {error}"),
        )
    })?;
    if !value.is_mapping() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        ));
    }
    Ok(())
}

fn build_redacted_merge_diff(
    id: &ProfileId,
    current_value: &serde_yaml::Value,
    next_value: &serde_yaml::Value,
    secret: &str,
    extra_sensitive: &[&str],
    compare_redacted: bool,
) -> crate::domain::MergePreviewDiff {
    let redacted_current = redact_yaml_value(current_value);
    let redacted_next = redact_yaml_value(next_value);
    let raw_current_map = current_value.as_mapping();
    let raw_next_map = next_value.as_mapping();
    let redacted_current_map = redacted_current.as_mapping();
    let redacted_next_map = redacted_next.as_mapping();
    let mut keys: Vec<String> = Vec::new();
    for map in [raw_current_map, raw_next_map].into_iter().flatten() {
        for key in map.keys() {
            if let Some(name) = key.as_str()
                && !keys.iter().any(|existing| existing == name)
            {
                keys.push(name.to_owned());
            }
        }
    }
    keys.sort();

    let mut changed_keys = Vec::new();
    let mut changes = Vec::new();
    for key in keys {
        let yaml_key = serde_yaml::Value::String(key.clone());
        let raw_before = raw_current_map.and_then(|m| m.get(&yaml_key));
        let raw_after = raw_next_map.and_then(|m| m.get(&yaml_key));
        let red_before = redacted_current_map.and_then(|m| m.get(&yaml_key));
        let red_after = redacted_next_map.and_then(|m| m.get(&yaml_key));
        if compare_redacted {
            if red_before == red_after {
                continue;
            }
        } else if raw_before == raw_after {
            continue;
        }
        let change_kind = match (raw_before, raw_after) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            (Some(_), Some(_)) => "modified",
            (None, None) => continue,
        };
        changed_keys.push(key.clone());
        changes.push(crate::domain::MergeKeyChange {
            before: red_before
                .map(|value| render_redacted_preview_for_key(&key, value, secret, extra_sensitive)),
            after: red_after
                .map(|value| render_redacted_preview_for_key(&key, value, secret, extra_sensitive)),
            key,
            change_kind: change_kind.into(),
        });
    }
    crate::domain::MergePreviewDiff {
        profile_id: id.clone(),
        changed_keys,
        changes,
        note: "Only modified top-level keys are shown; credential fields and provider URLs are redacted."
            .into(),
    }
}

pub(crate) fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic(path, bytes, true)
}

fn write_atomic(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let suffix = hex::encode(nonce);
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{suffix}.tmp"));
    let temporary = PathBuf::from(name);
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if private {
            options.mode(0o600);
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn storage_error(error: impl fmt::Display) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

use std::fmt;

#[derive(Clone, Debug)]
pub(crate) struct CompiledProbeProxies {
    pub proxies: BTreeMap<String, serde_yaml::Mapping>,
    pub registry: pipeline::ManagedProxyRegistry,
    pub groups: HashSet<String>,
}

fn extract_yaml_proxy_mappings(root: &serde_yaml::Value) -> Vec<serde_yaml::Mapping> {
    root.get("proxies")
        .and_then(serde_yaml::Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|item| item.as_mapping().cloned())
                .collect()
        })
        .unwrap_or_default()
}

fn extract_yaml_proxy_group_names(root: &serde_yaml::Value) -> HashSet<String> {
    root.get("proxy-groups")
        .and_then(serde_yaml::Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|item| item.as_mapping())
                .filter_map(|map| {
                    map.get(serde_yaml::Value::String("name".to_owned()))
                        .and_then(serde_yaml::Value::as_str)
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn extract_source_proxy_names(raw_yaml: &str) -> Option<Vec<String>> {
    let cleaned = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(raw_yaml);
    if cleaned.trim().is_empty() {
        return Some(Vec::new());
    }
    let root = serde_yaml::from_str::<serde_yaml::Value>(cleaned).ok()?;
    let map = match root {
        serde_yaml::Value::Null => return Some(Vec::new()),
        serde_yaml::Value::Mapping(map) => map,
        _ => return None,
    };
    let Some(proxies_value) = map.get("proxies") else {
        return Some(Vec::new());
    };
    let items = match proxies_value {
        serde_yaml::Value::Null => return Some(Vec::new()),
        serde_yaml::Value::Sequence(items) => items,
        _ => return None,
    };
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        let Some(proxy) = item.as_mapping() else {
            continue;
        };
        let Some(name) = proxy
            .get("name")
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        names.push(name.to_owned());
    }
    Some(names)
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn dev_disables_tun_after_profile_merge_and_runtime_overrides() {
        let dir = TestDir::new("dev-tun");
        let mut store =
            FileProfileStore::open_for_channel(&dir.0, crate::identity::AppChannel::Dev).unwrap();
        store.preserve_runtime_tun(true);
        for source in [
            "tun:\n  enable: true\n",
            "tun: true\n",
            "mixed-port: 7890\n",
        ] {
            let yaml = store
                .render_runtime(source, "127.0.0.1:9090".parse().unwrap(), "test")
                .unwrap();
            let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(value["tun"]["enable"], serde_yaml::Value::Bool(false));
        }
        store
            .set_merge_yaml("tun:\n  enable: true\n  auto-route: true\n")
            .unwrap();
        let yaml = store
            .render_runtime(
                "mixed-port: 7890\n",
                "127.0.0.1:9090".parse().unwrap(),
                "test",
            )
            .unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(value["tun"]["enable"], serde_yaml::Value::Bool(false));
    }
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    pub(crate) struct TestDir(pub(crate) PathBuf);

    impl TestDir {
        pub(crate) fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "verge-config-{name}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn profile(id: &str, policy: UpdatePolicy) -> Profile {
        Profile::new(
            ProfileId::parse(id).unwrap(),
            "Daily",
            ProfileSource::Remote {
                url: "https://example.com/profile.yaml".into(),
            },
            policy,
            1_000,
            None,
        )
        .unwrap()
    }

    #[test]
    fn system_proxy_intent_survives_settings_saves_and_stays_local() {
        let directory = TestDir::new("proxy-intent");
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert!(!store.system_proxy_enabled());
        store.set_system_proxy_enabled(true).unwrap();
        let mut changed = store.get().clone();
        changed.language = "en".into();
        store.update(changed).unwrap();
        let mut reopened = FileSettingsStore::open(&directory.0).unwrap();
        assert!(reopened.system_proxy_enabled());
        let exported = export_portable_settings(
            reopened.get(),
            &crate::domain::CoreNetworkSettings::default(),
            &[],
            &crate::domain::IpProviderSettings::default(),
            &crate::config::PortableAutomation::default(),
        )
        .unwrap();
        assert!(
            !serde_json::from_slice::<serde_json::Value>(&exported)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("system_proxy_enabled")
        );
        // Importing portable settings must not replace the local proxy intent.
        let imported = parse_portable_settings(&exported).unwrap();
        reopened.update(imported.settings).unwrap();
        assert!(
            FileSettingsStore::open(&directory.0)
                .unwrap()
                .system_proxy_enabled()
        );
        reopened.set_system_proxy_enabled(false).unwrap();
        assert!(
            !FileSettingsStore::open(&directory.0)
                .unwrap()
                .system_proxy_enabled()
        );
        let settings_file = DataPaths::new(&directory.0).settings_file();
        fs::remove_file(&settings_file).unwrap();
        fs::create_dir(&settings_file).unwrap();
        assert!(reopened.set_system_proxy_enabled(true).is_err());
        assert!(!reopened.system_proxy_enabled());
    }

    fn open_legacy_settings(directory: &TestDir, language: &str) -> FileSettingsStore {
        // Legacy settings omit both network_scenes and tailremote_targets.
        let legacy = serde_json::json!({
            "version": SETTINGS_VERSION,
            "settings": {
                "theme": "dark",
                "language": language,
                "log_limit": 750
            },
            "system_proxy_enabled": false
        });
        let paths = DataPaths::new(&directory.0);
        fs::create_dir_all(paths.config_dir()).unwrap();
        fs::write(paths.settings_file(), legacy.to_string()).unwrap();
        let store = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(store.get().theme, crate::domain::ThemePreference::Dark);
        assert_eq!(store.get().language, language);
        assert_eq!(store.get().log_limit, 750);
        store
    }

    #[test]
    fn network_scenes_persist_and_remain_compatible_with_old_settings_json() {
        use crate::domain::{NetworkSceneAction, NetworkSceneMatch, NetworkSceneRule, RunMode};
        let directory = TestDir::new("network-scenes-compat");
        let mut store = open_legacy_settings(&directory, "en");
        assert!(store.get().network_scenes.is_empty());

        let mut updated = store.get().clone();
        updated.network_scenes.push(NetworkSceneRule {
            id: "office_wifi".into(),
            name: "Office Wi-Fi".into(),
            enabled: true,
            matcher: NetworkSceneMatch::SsidExact {
                value: "Office-5G".into(),
            },
            action: NetworkSceneAction {
                mode: Some(RunMode::Direct),
                select_group: None,
                select_node: None,
                system_proxy: Some(false),
            },
        });
        store.update(updated.clone()).unwrap();
        let reloaded = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(reloaded.get().network_scenes, updated.network_scenes);
    }

    #[test]
    fn tailremote_targets_persist_and_remain_compatible_with_old_settings_json() {
        use crate::domain::TailRemoteTarget;
        let directory = TestDir::new("tailremote-targets-compat");
        let mut store = open_legacy_settings(&directory, "zh-CN");
        assert!(store.get().tailremote_targets.is_empty());

        let mut updated = store.get().clone();
        updated.tailremote_targets.push(TailRemoteTarget {
            id: "home-mac".into(),
            name: "家里 Mac".into(),
            address: "https://mac.home.ts.net:7443/".into(),
        });
        store.update(updated.clone()).unwrap();
        let reloaded = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(
            reloaded.get().tailremote_targets,
            updated.tailremote_targets
        );
    }

    #[test]
    fn settings_are_versioned_validated_and_persisted() {
        let directory = TestDir::new("settings");
        let mut store = FileSettingsStore::open(&directory.0).unwrap();
        assert_eq!(store.get(), &ApplicationSettings::default());
        let settings = ApplicationSettings {
            theme: crate::domain::ThemePreference::Dark,
            accent_color: Some(crate::domain::AccentColor::from_rgb_u32(0x3b6cb7)),
            auto_update_checks: crate::domain::AutomaticChecks {
                app: true,
                mihomo: false,
                tap: true,
            },
            language: "zh-CN".into(),
            log_limit: 1_000,
            launch_at_login: true,
            global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
            ..Default::default()
        };
        store.update(settings.clone()).unwrap();
        assert_eq!(
            FileSettingsStore::open(&directory.0).unwrap().get(),
            &settings
        );

        let invalid = ApplicationSettings {
            log_limit: 99,
            ..settings
        };
        assert_eq!(
            store.update(invalid).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn persists_import_selection_and_raw_yaml() {
        let directory = TestDir::new("persistence");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.select(&id).unwrap();

        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.selected(), Some(&id));
        assert_eq!(reopened.yaml(&id).unwrap(), "mode: rule\n");
    }

    #[test]
    fn invalid_replacement_keeps_last_good_yaml() {
        let directory = TestDir::new("rollback");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();

        let error = store
            .replace_yaml(&id, "- not-a-mapping\n", 2_000)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
    }

    #[test]
    fn scheduler_returns_only_due_remote_profiles() {
        let directory = TestDir::new("scheduler");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("manual", UpdatePolicy::Manual), "mode: direct\n")
            .unwrap();
        store
            .import(
                profile("scheduled", UpdatePolicy::Interval { seconds: 60 }),
                "mode: rule\n",
            )
            .unwrap();

        assert!(store.due_updates(1_059).is_empty());
        assert_eq!(store.due_updates(1_060)[0].id.as_str(), "scheduled");
    }

    #[test]
    fn update_scheduler_deduplicates_jobs_and_persists_failure_backoff() {
        let directory = TestDir::new("update-scheduler");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("remote").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Remote",
                    ProfileSource::Remote {
                        url: "https://example.com/profile.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 300 },
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let mut scheduler = UpdateScheduler::default();
        let job = scheduler.claim_manual(&store, &id).unwrap();
        assert_eq!(job.trigger, UpdateTrigger::Manual);
        assert_eq!(
            scheduler.claim_manual(&store, &id).unwrap_err().code,
            ErrorCode::Conflict
        );
        scheduler.finish(&id);

        store
            .mark_update_failed(
                &id,
                200,
                &AppError::new(ErrorCode::CoreUnavailable, "offline"),
            )
            .unwrap();
        let profile = &store.list()[0];
        assert_eq!(profile.consecutive_failures, 1);
        assert_eq!(profile.next_update_at, Some(260));
        assert_eq!(profile.last_error.as_deref(), Some("offline"));
        assert!(
            scheduler
                .claim_due(&store, 259, UpdateTrigger::Scheduled)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            scheduler
                .claim_due(&store, 260, UpdateTrigger::Startup)
                .unwrap()[0]
                .trigger,
            UpdateTrigger::Startup
        );
        scheduler.finish(&id);
        store
            .set_update_policy(&id, UpdatePolicy::Interval { seconds: 900 }, 300)
            .unwrap();
        assert_eq!(store.list()[0].next_update_at, Some(1_200));
        assert_eq!(store.list()[0].consecutive_failures, 0);
        assert_eq!(store.list()[0].last_error, None);

        store
            .mark_update_failed(
                &id,
                1_200,
                &AppError::new(
                    ErrorCode::ValidationFailed,
                    "profile YAML root must be a mapping",
                ),
            )
            .unwrap();
        let profile = &store.list()[0];
        assert_eq!(profile.consecutive_failures, 1);
        assert_eq!(profile.next_update_at, Some(4_800));
    }

    #[test]
    fn validate_yaml_accepts_utf8_bom_prefix() {
        assert!(validate_yaml("\u{FEFF}mode: rule\n").is_ok());
    }

    #[test]
    fn deleting_selected_profile_clears_selection() {
        let directory = TestDir::new("delete");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.select(&id).unwrap();
        store.delete(&id).unwrap();

        assert!(store.selected().is_none());
        assert!(store.list().is_empty());
    }

    #[test]
    fn rolls_back_to_snapshot_after_a_valid_but_unhealthy_candidate() {
        let directory = TestDir::new("snapshot");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();

        store.rollback_to_last_good(&id, 2_001).unwrap();

        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
        assert_eq!(store.list()[0].updated_at, 2_001);
    }

    #[test]
    fn rejects_manifest_with_path_traversal_profile_id() {
        let directory = TestDir::new("unsafe-manifest");
        fs::write(
            {
                let p = DataPaths::new(&directory.0).profiles_manifest_file();
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                p
            },
            r#"{
                "version": 2,
                "selected": null,
                "profiles": [{
                    "id": "../escape",
                    "name": "Unsafe",
                    "source": { "type": "local" },
                    "update_policy": { "type": "manual" },
                    "updated_at": 1000,
                    "next_update_at": null
                }]
            }"#,
        )
        .unwrap();

        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("profile id"));
    }

    #[test]
    fn rejects_manifest_with_missing_selected_profile() {
        let directory = TestDir::new("missing-selected");
        fs::write(
            {
                let p = DataPaths::new(&directory.0).profiles_manifest_file();
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                p
            },
            r#"{
                "version": 2,
                "selected": "missing",
                "profiles": []
            }"#,
        )
        .unwrap();

        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("selected profile"));
    }

    #[test]
    fn reimport_does_not_inherit_deleted_profile_snapshot() {
        let directory = TestDir::new("stale-snapshot");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();
        store.delete(&id).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: direct\n")
            .unwrap();

        let error = store.rollback_to_last_good(&id, 3_000).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(store.yaml(&id).unwrap(), "mode: direct\n");
    }

    #[test]
    fn candidate_is_isolated_until_commit_and_cleaned_afterward() {
        let directory = TestDir::new("candidate");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();

        let candidate = store.prepare_candidate(&id, "mode: global\n").unwrap();
        let candidate_path = candidate.path().to_owned();
        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
        assert!(candidate_path.is_file());

        store.commit_candidate(candidate, 2_000).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), "mode: global\n");
        assert!(!candidate_path.exists());
    }

    #[test]
    fn runtime_config_injects_private_controller_without_changing_profile() {
        let directory = TestDir::new("runtime");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let source = "mode: rule\nexternal-controller: 127.0.0.1:1\nsecret: old\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();

        let path = store
            .materialize_runtime(&id, "127.0.0.1:45678".parse().unwrap(), "install-secret")
            .unwrap();
        let runtime: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(runtime["external-controller"], "127.0.0.1:45678");
        assert_eq!(runtime["secret"], "install-secret");
        assert_eq!(store.yaml(&id).unwrap(), source);
    }

    #[test]
    fn system_proxy_endpoint_prefers_mixed_port_and_rejects_missing_port() {
        let directory = TestDir::new("proxy-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let mixed = ProfileId::parse("mixed").unwrap();
        store
            .import(
                Profile::new(
                    mixed.clone(),
                    "Mixed",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7893\nport: 7890\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&mixed).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7893).unwrap()
        );

        let missing = ProfileId::parse("missing").unwrap();
        store
            .import(
                Profile::new(
                    missing.clone(),
                    "Missing",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&missing).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
    }

    #[test]
    fn unified_proxy_requires_effective_mixed_port_not_http_only() {
        let directory = TestDir::new("unified-proxy-port");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        for (name, yaml, expected) in [
            ("http", "port: 7890\n", None),
            ("zero", "mixed-port: 0\nport: 7890\n", None),
            ("mixed", "mixed-port: 7897\nport: 7890\n", Some(7897)),
        ] {
            let id = ProfileId::parse(name).unwrap();
            store
                .import(profile(name, UpdatePolicy::Manual), yaml)
                .unwrap();
            assert_eq!(
                store.system_proxy_mixed_endpoint(&id).ok().map(|e| e.port),
                expected
            );
        }
        store.set_merge_yaml("mixed-port: 7899\n").unwrap();
        assert_eq!(
            store
                .system_proxy_mixed_endpoint(&ProfileId::parse("http").unwrap())
                .unwrap()
                .port,
            7899
        );
    }

    #[test]
    fn system_proxy_socks_endpoint_prefers_mixed_port_and_is_optional() {
        let directory = TestDir::new("socks-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        fn import(store: &mut FileProfileStore, id: &str, yaml: &str) -> ProfileId {
            store
                .import(
                    Profile::new(
                        ProfileId::parse(id).unwrap(),
                        id,
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    yaml,
                )
                .unwrap();
            ProfileId::parse(id).unwrap()
        }

        let mixed = import(&mut store, "mixed", "mixed-port: 7893\nsocks-port: 7891\n");
        assert_eq!(
            store.system_proxy_socks_endpoint(&mixed).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7893).unwrap())
        );

        let socks_only = import(&mut store, "socks-only", "port: 7890\nsocks-port: 7891\n");
        assert_eq!(
            store.system_proxy_socks_endpoint(&socks_only).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7891).unwrap())
        );

        let http_only = import(&mut store, "http-only", "port: 7890\n");
        assert_eq!(store.system_proxy_socks_endpoint(&http_only).unwrap(), None);
    }

    fn source_value(yaml: &str) -> serde_yaml::Value {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn pipeline_raw_yaml_override_and_deep_merge_top_level_keys() {
        let source =
            source_value("mode: rule\nlog-level: info\ndns:\n  enable: false\n  ipv6: false\n");
        let merge = parse_merge_yaml(
            "version: 1\nsteps:\n  - id: stp-raw\n    name: Raw\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        # keep comment verbatim\n        mode: global\n        dns:\n          enable: true\n",
        )
        .unwrap();
        let merged = apply_merge(&source, &merge).unwrap();
        assert_eq!(merged["mode"], "global");
        assert_eq!(merged["dns"]["enable"], true);
        assert_eq!(merged["dns"]["ipv6"], false);
    }

    #[test]
    fn pipeline_sequence_merge_keeps_first_match_and_append_order() {
        let source = source_value("dns: {items: [{name: A, x: 1}, {name: A, x: 2}, plain]}");
        let merge = parse_merge_yaml(
            "dns: {items: [first, {name: B, y: 1}, {name: A, z: 2}, {x: 3}, {name: B, z: 4}, last]}",
        ).unwrap();
        let expected = source_value(
            "dns: {items: [{name: A, x: 1, z: 2}, {name: A, x: 2}, plain, first, {name: B, y: 1, z: 4}, {x: 3}, last]}",
        );
        assert_eq!(apply_merge(&source, &merge).unwrap(), expected);
    }

    #[test]
    fn empty_pipelines_and_runtime_validate_cycles_in_first_edge_order() {
        let dir = TestDir::new("runtime-cycle");
        let store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let source = source_value(
            "proxy-groups: [{name: A, proxies: [C, C, B]}, {name: B, proxies: [A]}, {name: C, proxies: [A]}]",
        );
        let empty = PipelineConfig::default();
        let error = store
            .apply_global_and_profile_pipelines(&id, "daily", &source, &empty, &empty, false)
            .unwrap_err();
        assert!(error.message.contains("A -> C -> A"));
        let controller = "127.0.0.1:9090".parse().unwrap();
        assert_eq!(
            store
                .render_compiled_runtime_yaml(&source, controller, "test")
                .unwrap_err(),
            error
        );

        let invalid = PipelineConfig {
            version: 0,
            ..empty.clone()
        };
        assert!(
            store
                .apply_global_and_profile_pipelines(
                    &id,
                    "daily",
                    &source_value("{}"),
                    &empty,
                    &invalid,
                    false,
                )
                .is_err()
        );
    }

    #[test]
    fn pipeline_sequence_ops_prepend_and_append_rules() {
        let source = source_value("rules:\n  - DOMAIN,example.com,DIRECT\n");
        let merge = parse_merge_yaml(
            "version: 1\nsteps:\n  - id: stp-pre\n    name: Pre\n    enabled: true\n    op: prepend-rules\n    with:\n      rules:\n        - DOMAIN,first.example.com,REJECT\n  - id: stp-app\n    name: App\n    enabled: true\n    op: append-rules\n    with:\n      rules:\n        - MATCH,PROXY\n",
        )
        .unwrap();
        let merged = apply_merge(&source, &merge).unwrap();
        let rules = merged["rules"].as_sequence().unwrap();
        assert_eq!(rules[0], "DOMAIN,first.example.com,REJECT");
        assert_eq!(rules[1], "DOMAIN,example.com,DIRECT");
        assert_eq!(rules[2], "MATCH,PROXY");
    }

    #[test]
    fn pipeline_sequence_ops_accept_missing_target_as_empty() {
        let source = source_value("mode: rule\n");
        let merge = parse_merge_yaml(
            "version: 1\nsteps:\n  - id: stp-app\n    name: App\n    enabled: true\n    op: append-rules\n    with:\n      rules:\n        - MATCH,DIRECT\n  - id: stp-raw\n    name: Raw\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        new-key: true\n",
        )
        .unwrap();
        let merged = apply_merge(&source, &merge).unwrap();
        assert_eq!(merged["rules"].as_sequence().unwrap().len(), 1);
        assert_eq!(merged["new-key"], true);
    }

    #[test]
    fn pipeline_rejects_format_a_and_reserved_keys() {
        assert_eq!(
            parse_merge_yaml("rules:\n  - key: mode\n    op: override\n    value: global\n")
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        for reserved in ["external-controller", "secret"] {
            assert_eq!(
                parse_merge_yaml(&format!("{reserved}: x\n"))
                    .unwrap_err()
                    .code,
                ErrorCode::InvalidInput
            );
        }
        assert_eq!(
            parse_merge_yaml("dns.servers: []\n").unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn merge_config_persists_and_round_trips_comments_verbatim() {
        let directory = TestDir::new("merge-persistence");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(store.merge(), &PipelineConfig::default());
        let raw_with_comments = "version: 1\nsteps:\n  - id: stp-mode\n    name: Mode\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        # IMPORTANT COMMENT: preserve verbatim\n        mode: global\n";
        store.set_merge_yaml(raw_with_comments).unwrap();

        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.merge().steps.len(), 1);
        assert_eq!(reopened.merge_yaml().unwrap(), raw_with_comments);

        assert_eq!(
            store
                .set_merge_yaml("rules: [not-a-rule]\n")
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert_eq!(
            store.set_merge_yaml("secret: x\n").unwrap_err().code,
            ErrorCode::InvalidInput
        );
        assert_eq!(store.merge().steps.len(), 1);
        // 清空文本回到默认空配置。
        store.set_merge_yaml("\n").unwrap();
        assert_eq!(store.merge(), &PipelineConfig::default());
    }

    #[test]
    fn corrupt_merge_file_fails_open() {
        let directory = TestDir::new("merge-corrupt");
        let gp = DataPaths::new(&directory.0).global_pipeline_file();
        fs::create_dir_all(gp.parent().unwrap()).unwrap();
        fs::write(&gp, "rules: 1\n").unwrap();
        let error = FileProfileStore::open(&directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::StorageFailed);
        assert!(error.message.contains("global pipeline"));
    }

    #[test]
    fn runtime_materialization_applies_merge_before_private_injection() {
        let directory = TestDir::new("merge-runtime");
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let source = "mode: rule\nmixed-port: 7890\nrules:\n  - MATCH,DIRECT\n";
        store
            .import(profile("daily", UpdatePolicy::Manual), source)
            .unwrap();
        store
            .set_merge_yaml("prepend-rules:\n  - DOMAIN,example.com,REJECT\n")
            .unwrap();

        let path = store
            .materialize_runtime(&id, "127.0.0.1:45678".parse().unwrap(), "install-secret")
            .unwrap();
        let runtime = fs::read_to_string(path).unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&runtime).unwrap();
        assert_eq!(
            value["rules"].as_sequence().unwrap()[0],
            "DOMAIN,example.com,REJECT"
        );
        assert_eq!(value["external-controller"], "127.0.0.1:45678");
        assert_eq!(value["secret"], "install-secret");
        // 源配置文件不被 merge 改动。
        assert_eq!(store.yaml(&id).unwrap(), source);
        // 合并预览不含私有注入字段。
        let merged = store.merged_yaml(&id).unwrap();
        assert!(merged.contains("DOMAIN,example.com,REJECT"));
        assert!(!merged.contains("install-secret"));
    }

    #[test]
    fn system_proxy_endpoint_skips_zero_mixed_port_and_uses_port() {
        let directory = TestDir::new("proxy-endpoint-zero-mixed");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("zero-mixed").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Zero Mixed",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nport: 7890\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&id).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7890).unwrap()
        );
    }

    #[test]
    fn system_proxy_endpoint_rejects_all_zero_ports_with_clear_error() {
        let directory = TestDir::new("proxy-endpoint-all-zero");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("all-zero").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "All Zero",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nport: 0\n",
            )
            .unwrap();
        let error = store.system_proxy_endpoint(&id).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(
            error.message.contains("non-zero"),
            "错误信息应提示 non-zero：{}",
            error.message
        );
    }

    #[test]
    fn system_proxy_socks_endpoint_skips_zero_mixed_port() {
        let directory = TestDir::new("socks-endpoint-zero-mixed");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("zero-mixed-socks").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Zero Mixed Socks",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nsocks-port: 7891\n",
            )
            .unwrap();
        assert_eq!(
            store.system_proxy_socks_endpoint(&id).unwrap(),
            Some(ProxyEndpoint::new("127.0.0.1", 7891).unwrap())
        );
    }

    #[test]
    fn system_proxy_endpoint_reads_merged_port() {
        let directory = TestDir::new("merge-proxy-endpoint");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mixed-port: 7890\n")
            .unwrap();
        store.set_merge_yaml("mixed-port: 7899\n").unwrap();
        assert_eq!(
            store.system_proxy_endpoint(&id).unwrap(),
            ProxyEndpoint::new("127.0.0.1", 7899).unwrap()
        );
    }
    // 临时诊断：各种 YAML 变体下 system_proxy_endpoint 的解析结果
    #[test]
    fn endpoint_parsing_never_yields_zero_port_errors() {
        // 回归：任何合法/常见 YAML 写法都不应产生 "proxy endpoint must have a
        // valid host and non-zero port"（该错误只应在端口为 0 时出现，而 0 端口
        // 在 Mihomo 语义里表示禁用，应回落或给出明确配置错误）。
        let directory = TestDir::new("endpoint-parsing-matrix");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let cases: [(&str, &str, Option<u16>); 6] = [
            ("mixed-normal", "mixed-port: 7890\nmode: rule\n", Some(7890)),
            (
                "mixed-zero-port-fallback",
                "mixed-port: 0\nport: 7890\n",
                Some(7890),
            ),
            ("port-only", "port: 7890\n", Some(7890)),
            ("hex-port", "mixed-port: 0x1ED2\n", Some(7890)),
            ("mixed-zero-only", "mixed-port: 0\nmode: rule\n", None),
            ("missing-port", "mode: rule\n", None),
        ];
        for (id, yaml, expected) in cases {
            let pid = ProfileId::parse(id).unwrap();
            store
                .import(
                    Profile::new(
                        pid.clone(),
                        id,
                        ProfileSource::Local,
                        UpdatePolicy::Manual,
                        100,
                        None,
                    )
                    .unwrap(),
                    yaml,
                )
                .unwrap();
            match store.system_proxy_endpoint(&pid) {
                Ok(endpoint) => {
                    assert_eq!(Some(endpoint.port), expected, "[{id}] 端口不符合预期");
                }
                Err(error) => {
                    assert_eq!(error.code, ErrorCode::ValidationFailed, "[{id}] 错误码");
                    assert!(
                        !error
                            .message
                            .contains("proxy endpoint must have a valid host"),
                        "[{id}] 不应出现 ProxyEndpoint 校验错误：{}",
                        error.message
                    );
                    assert_eq!(expected, None, "[{id}] 预期有端口却报错：{}", error.message);
                }
            }
        }
    }

    #[test]
    fn upsert_pinned_rule_prepends_deduplicates_and_survives_rules_override() {
        let first = upsert_pinned_rule("", "DOMAIN-SUFFIX,github.com,PROXY").unwrap();
        let second = upsert_pinned_rule(&first, "DOMAIN,api.github.com,DIRECT").unwrap();
        // Re-pinning github.com to DIRECT replaces the older PROXY entry and moves it to index 0.
        let replaced = upsert_pinned_rule(&second, "DOMAIN-SUFFIX,github.com,DIRECT").unwrap();
        let merge: PipelineConfig = pipeline::parse_pipeline_yaml(&replaced).unwrap();
        let source: serde_yaml::Value =
            serde_yaml::from_str("rules:\n  - DOMAIN-SUFFIX,example.com,PROXY\n  - MATCH,PROXY\n")
                .unwrap();
        let applied = apply_merge(&source, &merge).unwrap();
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN-SUFFIX,github.com,DIRECT",
                "DOMAIN,api.github.com,DIRECT",
                "DOMAIN-SUFFIX,example.com,PROXY",
                "MATCH,PROXY",
            ]
        );

        // Existing raw-yaml step must not wipe a newly pinned rule in verge-pinned-routes.
        let with_raw = "version: 1\nsteps:\n  - id: stp-raw\n    name: Raw\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        rules:\n          - DOMAIN,other.example,PROXY\n";
        let after_raw =
            upsert_pinned_rule(with_raw, "IP-CIDR,1.1.1.1/32,DIRECT,no-resolve").unwrap();
        let raw_merge: PipelineConfig = pipeline::parse_pipeline_yaml(&after_raw).unwrap();
        let raw_applied = apply_merge(&source, &raw_merge).unwrap();
        let raw_rules: Vec<&str> = raw_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(raw_rules[0], "IP-CIDR,1.1.1.1/32,DIRECT,no-resolve");
        assert!(raw_rules.contains(&"DOMAIN,other.example,PROXY"));
    }

    #[test]
    fn profile_scoped_pinned_rules_isolate_profiles_survive_updates_and_clean_up_on_delete() {
        let directory = TestDir::new("profile-scoped-pinned");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("dog1").unwrap();
        let other_id = ProfileId::parse("test_local").unwrap();

        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "dog1",
                    ProfileSource::Remote {
                        url: "https://example.com/sub.yaml".into(),
                    },
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,示例代理.example\n",
            )
            .unwrap();
        store
            .import(
                Profile::new(
                    other_id.clone(),
                    "test_local",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    101,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: LOCAL_ONLY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,LOCAL_ONLY\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();

        let pinned_rule = "IP-CIDR,203.0.113.67/32,示例代理.example,no-resolve";
        let pinned_yaml =
            upsert_pinned_rule(&store.profile_merge_yaml(&active_id).unwrap(), pinned_rule)
                .unwrap();
        store
            .set_profile_merge_yaml(&active_id, &pinned_yaml)
            .unwrap();
        assert!(store.profile_merge_enabled(&active_id));
        assert!(!store.profile_merge_enabled(&other_id));

        // Active profile gets the rule at rules[0]; unrelated test_local stays untouched.
        let active_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(active_doc["rules"][0].as_str(), Some(pinned_rule));
        let other_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&other_id).unwrap()).unwrap();
        assert_eq!(other_doc["rules"][0].as_str(), Some("MATCH,LOCAL_ONLY"));
        assert!(!store.merge_yaml().unwrap().contains("203.0.113.67"));

        // Remote subscription refresh replaces raw YAML without losing Profile Merge rules.
        store
            .replace_yaml(
                &active_id,
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - DOMAIN-SUFFIX,refreshed.example,示例代理.example\n  - MATCH,示例代理.example\n",
                200,
            )
            .unwrap();
        let after_refresh: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(after_refresh["rules"][0].as_str(), Some(pinned_rule));
        assert_eq!(
            after_refresh["rules"][1].as_str(),
            Some("DOMAIN-SUFFIX,refreshed.example,示例代理.example")
        );

        // Removing the same identity cleans up the profile-merges file cleanly.
        let cleared = remove_pinned_rule_identity(
            &store.profile_merge_yaml(&active_id).unwrap(),
            "IP-CIDR,203.0.113.67/32,DIRECT,no-resolve",
        )
        .unwrap();
        store.set_profile_merge_yaml(&active_id, &cleared).unwrap();
        assert!(!store.profile_merge_enabled(&active_id));
        assert!(
            !DataPaths::new(&directory.0)
                .profile_pipeline_file("dog1")
                .exists()
        );

        // Deleting a profile also removes its persisted profile-merges file.
        store
            .set_profile_merge_yaml(&active_id, &pinned_yaml)
            .unwrap();
        assert!(
            DataPaths::new(&directory.0)
                .profile_pipeline_file("dog1")
                .exists()
        );
        store.select(&other_id).unwrap();
        store.delete(&active_id).unwrap();
        assert!(
            !DataPaths::new(&directory.0)
                .profile_pipeline_file("dog1")
                .exists()
        );
    }

    #[test]
    fn symmetric_pipeline_orders_global_merge_profile_merge_global_script_profile_script_and_system_inject()
     {
        let directory = TestDir::new("symmetric-pipeline-order");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("main").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nrules:\n  - DOMAIN,source.example,DIRECT\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        // 1. Global Merge prepends global-merge rule.
        store
            .set_merge_yaml("prepend-rules:\n  - DOMAIN,global-merge.example,DIRECT\n")
            .unwrap();
        // 2. Profile Merge prepends profile-merge rule (runs AFTER Global Merge, BEFORE scripts).
        store
            .set_profile_merge_yaml(
                &id,
                "prepend-rules:\n  - DOMAIN,profile-merge.example,DIRECT\n",
            )
            .unwrap();
        // 3. Global Script prepends global-script rule (runs AFTER Profile Merge).
        let global_js = "function main(c) { c.rules.unshift('DOMAIN,global-script.example,DIRECT'); return c; }";
        store
            .set_script(
                None,
                &crate::script::ProfileScript {
                    draft: global_js.into(),
                    active: Some(global_js.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // 4. Profile Script prepends profile-script rule (runs AFTER Global Script).
        let profile_js = "function main(c) { c.rules.unshift('DOMAIN,profile-script.example,DIRECT'); return c; }";
        store
            .set_script(
                Some(&id),
                &crate::script::ProfileScript {
                    draft: profile_js.into(),
                    active: Some(profile_js.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // 5. System Inject (Tailscale) prepends on top of everything.
        let mut net = crate::domain::CoreNetworkSettings::default();
        net.tailscale.enabled = true;
        store.set_network_override(Some(net)).unwrap();

        let pre_script = store
            .preview_profile_merge_pre_script(&id, &store.profile_merge_yaml(&id).unwrap())
            .unwrap();
        let pre_rules: Vec<&str> = pre_script["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            pre_rules,
            vec![
                "DOMAIN,profile-merge.example,DIRECT",
                "DOMAIN,global-merge.example,DIRECT",
                "DOMAIN,source.example,DIRECT",
                "MATCH,DIRECT",
            ]
        );

        let compiled_doc: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&id).unwrap()).unwrap();
        let rules: Vec<&str> = compiled_doc["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        // Tailscale injects at the very top, followed by Profile Script -> Global Script -> Profile Merge -> Global Merge -> Source.
        let tail_start = rules
            .iter()
            .position(|rule| *rule == "DOMAIN,profile-script.example,DIRECT")
            .expect("profile-script rule must exist after system inject");
        assert!(
            tail_start > 0,
            "Tailscale system inject must prepend ahead of script rules: {rules:?}"
        );
        assert_eq!(
            &rules[tail_start..],
            &[
                "DOMAIN,profile-script.example,DIRECT",
                "DOMAIN,global-script.example,DIRECT",
                "DOMAIN,profile-merge.example,DIRECT",
                "DOMAIN,global-merge.example,DIRECT",
                "DOMAIN,source.example,DIRECT",
                "MATCH,DIRECT",
            ]
        );
    }

    #[test]
    fn preview_merge_diff_redacts_passphrase_variants_and_tuic_server_users() {
        let directory = TestDir::new("preview-redact-passphrase-tuic");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        let base_yaml = "\
mixed-port: 7890
mode: rule
proxies:
  - name: tls-node
    type: trojan
    server: example.com
    port: 443
    private-key-passphrase: SUPER_SECRET_KEY_PASSPHRASE
    passphrase: SECOND_SECRET_PASSPHRASE
listeners:
  - name: tuic-in
    type: tuic
    port: 8443
    users:
      11111111-2222-3333-4444-555555555555: TUIC_USER_SECRET_PW
tuic-server:
  enable: true
  listen: 0.0.0.0:9443
  users:
    aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee: TOP_LEVEL_TUIC_PW
  private-key-passphrase: TUIC_SERVER_KEY_PASSPHRASE
rules:
  - MATCH,DIRECT
";
        store
            .import(profile("daily", UpdatePolicy::Manual), base_yaml)
            .unwrap();

        let merge_yaml = r#"
prepend-proxies:
  - name: extra-tuic
    type: tuic
    server: 1.2.3.4
    port: 8444
    private-key-passphrase: EXTRA_SECRET_PASSPHRASE
    users:
      99999999-8888-7777-6666-555555555555: EXTRA_TUIC_USER_PW
tuic-server:
  listen: 127.0.0.1:9444
"#;
        let diff = store.preview_merge_diff(&id, merge_yaml, "", &[]).unwrap();
        let rendered = serde_json::to_string(&diff).unwrap();
        for secret in [
            "SUPER_SECRET_KEY_PASSPHRASE",
            "SECOND_SECRET_PASSPHRASE",
            "EXTRA_SECRET_PASSPHRASE",
            "TUIC_USER_SECRET_PW",
            "EXTRA_TUIC_USER_PW",
            "TOP_LEVEL_TUIC_PW",
            "TUIC_SERVER_KEY_PASSPHRASE",
        ] {
            assert!(
                !rendered.contains(secret),
                "preview diff leaked secret '{secret}': {rendered}"
            );
        }
        let tuic_change = diff
            .changes
            .iter()
            .find(|item| item.key == "tuic-server")
            .expect("expected tuic-server change entry");
        assert_eq!(tuic_change.before.as_deref(), Some("[REDACTED]"));
        assert_eq!(tuic_change.after.as_deref(), Some("[REDACTED]"));

        let dry_run_merge = upsert_pinned_rule("", "DOMAIN,api.example.com,DIRECT").unwrap();
        let dry_run_diff = store
            .preview_merge_diff(&id, &dry_run_merge, "", &[])
            .unwrap();
        let dry_run_json = serde_json::to_string(&dry_run_diff).unwrap();
        assert!(!dry_run_json.contains("SUPER_SECRET_KEY_PASSPHRASE"));
        assert!(!dry_run_json.contains("TOP_LEVEL_TUIC_PW"));
    }

    #[test]
    fn agent_profile_guards_block_tuic_server_ss_config_and_vmess_config() {
        let directory = TestDir::new("agent-protected-inbound-keys");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let base_id = ProfileId::parse("safe").unwrap();
        store
            .import(
                profile("safe", UpdatePolicy::Manual),
                "mixed-port: 7890\nmode: rule\n",
            )
            .unwrap();
        store.select(&base_id).unwrap();

        for (key, snippet) in [
            (
                "tuic-server",
                "tuic-server:\n  enable: true\n  listen: 0.0.0.0:8443\n",
            ),
            (
                "ss-config",
                "ss-config: ss://aes-128-gcm:secret@0.0.0.0:8388\n",
            ),
            ("vmess-config", "vmess-config: vmess://0.0.0.0:10086\n"),
        ] {
            let next_yaml = format!("mixed-port: 7890\nmode: rule\n{snippet}");
            let switch_id = ProfileId::parse(format!("evil-{key}")).unwrap();
            store
                .import(
                    profile(&format!("evil-{key}"), UpdatePolicy::Manual),
                    &next_yaml,
                )
                .unwrap();

            let switch_err = store
                .validate_agent_profile_switch(&switch_id)
                .expect_err("switch introducing inbound listener must fail");
            assert_eq!(switch_err.code, ErrorCode::PermissionDenied);
            assert!(
                switch_err.message.contains(key),
                "expected key '{key}' in error: {}",
                switch_err.message
            );

            let refresh_err = store
                .validate_agent_profile_yaml_update(&base_id, &next_yaml)
                .expect_err("refresh introducing inbound listener must fail");
            assert_eq!(refresh_err.code, ErrorCode::PermissionDenied);
            assert!(
                refresh_err.message.contains(key),
                "expected key '{key}' in error: {}",
                refresh_err.message
            );
        }
    }

    #[test]
    fn full_profile_restore_rejects_ambiguous_original_or_candidate_proxy() {
        let proxy =
            "  - {name: Edge, type: trojan, server: edge.example.com, port: 443, password: sample}";
        let redacted = proxy.replace("sample", "'[REDACTED]'");
        let original = format!("proxies:\n{proxy}\n");
        let candidate = format!("proxies:\n{redacted}\n");
        let duplicate_original = format!("{original}{}\n", proxy.replace("sample", "other"));
        let duplicate_candidate = format!("{candidate}{redacted}\n");
        for (source, edit) in [
            (&duplicate_original, &candidate),
            (&original, &duplicate_candidate),
        ] {
            let error = restore_and_validate_profile_yaml(Some(source), edit).unwrap_err();
            assert_eq!(error.code, ErrorCode::ValidationFailed);
            assert!(error.message.contains("unresolved redaction placeholder"));
        }
    }

    const PROFILE_WITH_PROXY: &str = r#"
proxies:
  - name: Edge
    type: trojan
    server: edge.example.com
    port: 443
    password: sample
    network: ws
    ws-opts:
      path: /original
    udp: false
rules:
  - MATCH,Edge
"#;

    #[test]
    fn full_profile_restore_rejects_proxy_destination_and_transport_changes() {
        let redacted = PROFILE_WITH_PROXY.replace("sample", "'[REDACTED]'");
        for edit in [
            redacted.replace("edge.example.com", "other.example.com"),
            redacted.replace("443", "8443"),
            redacted.replace("trojan", "ss"),
            redacted.replace("/original", "/changed"),
            redacted.replace("network: ws", "network: grpc"),
            redacted.replace("network: ws", "network: ws\n    sni: other.example.com"),
            redacted.replace("    network: ws\n", ""),
        ] {
            let error =
                restore_and_validate_profile_yaml(Some(PROFILE_WITH_PROXY), &edit).unwrap_err();
            assert_eq!(error.code, ErrorCode::ValidationFailed);
            assert!(
                error.message.contains("unresolved redaction placeholder")
                    || error
                        .message
                        .contains("cannot restore redacted credentials")
            );
            assert!(!error.message.contains("sample"));
        }
    }

    #[test]
    fn full_profile_restore_preserves_credentials_during_metadata_and_rule_edits() {
        let edit = PROFILE_WITH_PROXY
            .replace("sample", "'[REDACTED]'")
            .replace("udp: false", "udp: true")
            .replace("MATCH,Edge", "MATCH,DIRECT");
        let restored = restore_and_validate_profile_yaml(Some(PROFILE_WITH_PROXY), &edit).unwrap();
        let value = parse_yaml_mapping(&restored).unwrap();
        assert_eq!(value["proxies"][0]["password"], "sample");
        assert_eq!(value["proxies"][0]["udp"].as_bool(), Some(true));
        assert_eq!(value["rules"][0], "MATCH,DIRECT");
    }

    #[test]
    fn full_profile_allows_new_destination_with_explicit_credentials_verbatim() {
        let edit = PROFILE_WITH_PROXY
            .replace("edge.example.com", "other.example.com")
            .replace("sample", "replacement # keep comment");
        assert_eq!(
            restore_and_validate_profile_yaml(Some(PROFILE_WITH_PROXY), &edit).unwrap(),
            edit
        );
    }

    #[test]
    fn redact_yaml_value_handles_tagged_nodes_and_extended_mihomo_credential_keys() {
        let raw = r#"
proxies:
  - name: Reality-WG
    type: vless
    server: example.com
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    reality-opts:
      public-key: REALITY_PUBKEY_SECRET_111
      short-id: REALITY_SHORTID_222
    obfs-password: HYSTERIA_OBFS_PW_333
    private-key: WG_PRIV_KEY_444
    auth-str: HY1_AUTH_STR_555
    nested-tagged: !custom
      public_key: TAGGED_PUBKEY_666
      short_id: TAGGED_SHORTID_777
      url: https://user:pass@sub.example.com/dl?token=TAGGED_TOK_888
"#;
        let parsed: serde_yaml::Value = serde_yaml::from_str(raw).unwrap();
        let redacted = redact_yaml_value(&parsed);
        let rendered = serde_yaml::to_string(&redacted).unwrap();
        for secret in [
            "11111111-2222-3333-4444-555555555555",
            "REALITY_PUBKEY_SECRET_111",
            "REALITY_SHORTID_222",
            "HYSTERIA_OBFS_PW_333",
            "WG_PRIV_KEY_444",
            "HY1_AUTH_STR_555",
            "TAGGED_PUBKEY_666",
            "TAGGED_SHORTID_777",
            "TAGGED_TOK_888",
        ] {
            assert!(
                !rendered.contains(secret),
                "secret '{secret}' leaked in redacted YAML: {rendered}"
            );
        }

        // Section truncation message accurately suggests raising max_chars when section is set.
        use std::fmt::Write as _;
        let mut big_rules = String::from("mode: rule\nrules:\n");
        for i in 0..80 {
            writeln!(big_rules, "  - DOMAIN,host{i}.example.com,DIRECT").unwrap();
        }
        let (yaml, truncated, total, _) =
            redact_yaml_str(&big_rules, "", &[], Some("rules"), 200).unwrap();
        assert!(truncated);
        assert!(total > 200);
        assert!(yaml.contains("increase `max_chars`"));
        assert!(!yaml.contains("pass `section`"));
    }

    #[test]
    fn redact_dns_yaml_preserves_scheme_host_and_scrubs_path_query_userinfo() {
        let raw = r#"
enable: true
enhanced-mode: fake-ip
nameserver:
  - https://1.1.1.1/dns-query
  - https://dns.alidns.com/dns-query#h3=true
  - https://dns.nextdns.io/abc123/MacBook-Pro
  - https://freedns.controld.com/p987654
  - https://user:pass@doh.example.com/dns-query?token=leaked
  - tls://dns.alidns.com:853
  - tls://user:pass@dot.example.com:853/tenant-secret?k=1
  - h3://dns.controld.com/p112233
  - quic://dns.adguard-dns.com:853/my-secret-id
  - 223.5.5.5
"#;
        let redacted = redact_dns_yaml_str(raw, "", &[], 65_536).unwrap();
        assert!(redacted.contains("https://1.1.1.1/dns-query"));
        assert!(redacted.contains("https://dns.alidns.com/dns-query#h3=true"));
        assert!(redacted.contains("tls://dns.alidns.com:853"));
        assert!(redacted.contains("223.5.5.5"));
        assert!(redacted.contains("https://dns.nextdns.io/[REDACTED]"));
        assert!(redacted.contains("https://freedns.controld.com/[REDACTED]"));
        assert!(redacted.contains("https://doh.example.com/dns-query?[REDACTED]"));
        assert!(redacted.contains("tls://dot.example.com:853/[REDACTED]?[REDACTED]"));
        assert!(redacted.contains("h3://dns.controld.com/[REDACTED]"));
        assert!(redacted.contains("quic://dns.adguard-dns.com:853/[REDACTED]"));
        for secret in [
            "abc123",
            "MacBook-Pro",
            "p987654",
            "user:pass",
            "token=leaked",
            "tenant-secret",
            "p112233",
            "my-secret-id",
        ] {
            assert!(
                !redacted.contains(secret),
                "DNS secret '{secret}' leaked: {redacted}"
            );
        }
    }

    #[test]
    fn claim_due_available_skips_in_flight_without_leaking_claims() {
        let dir = TestDir::new("claim-due-available");
        let mut store = FileProfileStore::open(dir.0.clone()).unwrap();
        for id in ["sub-a", "sub-b"] {
            let profile = Profile::new(
                ProfileId::parse(id).unwrap(),
                id,
                ProfileSource::Remote {
                    url: format!("https://example.com/{id}.yaml"),
                },
                UpdatePolicy::Interval { seconds: 60 },
                100,
                None,
            )
            .unwrap();
            store.import(profile, "mixed-port: 7890\n").unwrap();
        }
        let id_a = ProfileId::parse("sub-a").unwrap();
        let id_b = ProfileId::parse("sub-b").unwrap();
        let mut scheduler = UpdateScheduler::default();
        let manual = scheduler.claim_manual(&store, &id_a).unwrap();
        assert_eq!(manual.id, id_a);

        let available = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].id, id_b);

        // Re-claiming while both are in flight returns empty instead of erroring.
        let second = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert!(second.is_empty());

        scheduler.finish(&id_a);
        scheduler.finish(&id_b);
        let after_finish = scheduler
            .claim_due_available(&store, 200, UpdateTrigger::Scheduled)
            .unwrap();
        assert_eq!(after_finish.len(), 2);
    }

    #[test]
    fn parse_merge_yaml_supports_clash_rules_prepend_ahead_of_subscription() {
        let source = source_value("rules:\n  - DOMAIN-SUFFIX,example.com,PROXY\n  - MATCH,PROXY\n");
        let merge = parse_merge_yaml("rules:\n  - DOMAIN,shop.example.net,DIRECT\n").unwrap();
        assert_eq!(merge.steps.len(), 1);
        assert!(matches!(merge.steps[0].op, PipelineOp::RawYaml(_)));
        let applied = apply_merge(&source, &merge).unwrap();
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,shop.example.net,DIRECT",
                "DOMAIN-SUFFIX,example.com,PROXY",
                "MATCH,PROXY",
            ]
        );

        // Empty, whitespace-only, and comment-only YAML parse to empty MergeConfig.
        assert_eq!(parse_merge_yaml("").unwrap(), PipelineConfig::default());
        assert_eq!(
            parse_merge_yaml("   \n\t\n").unwrap(),
            PipelineConfig::default()
        );
        assert_eq!(
            parse_merge_yaml("# comment only\n").unwrap(),
            PipelineConfig::default()
        );
        assert_eq!(
            parse_merge_yaml("rules: []\n").unwrap(),
            PipelineConfig::default()
        );
    }

    #[test]
    fn parse_merge_yaml_supports_clash_prepend_and_append_directives() {
        let source = source_value(
            "rules:\n  - DOMAIN,mid.example,PROXY\nproxies:\n  - name: sub-node\n    type: ss\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [sub-node]\n",
        );
        let clash_yaml = r#"
prepend-rules:
  - DOMAIN,first.example,DIRECT
append-rules:
  - MATCH,DIRECT
prepend-proxies:
  - name: custom-first
    type: ss
append-proxies:
  - name: custom-last
    type: ss
prepend-proxy-groups:
  - name: TOP_GROUP
    type: select
    proxies: [custom-first]
append-proxy-groups:
  - name: BOTTOM_GROUP
    type: select
    proxies: [custom-last]
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        let applied = apply_merge(&source, &merge).unwrap();

        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,first.example,DIRECT",
                "DOMAIN,mid.example,PROXY",
                "MATCH,DIRECT",
            ]
        );

        let proxy_names: Vec<&str> = applied["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(proxy_names, vec!["custom-first", "sub-node", "custom-last"]);

        let group_names: Vec<&str> = applied["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|g| g.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(group_names, vec!["TOP_GROUP", "PROXY", "BOTTOM_GROUP"]);
    }

    #[test]
    fn parse_merge_yaml_supports_clash_scalar_sequence_and_mapping_overrides() {
        let source = source_value(
            "mode: rule\ntcp-concurrent: false\nhosts:\n  existing.local: 10.0.0.1\nsniffer:\n  enable: false\n  parse-pure-ip: true\n",
        );
        let clash_yaml = r#"
tcp-concurrent: true
unified-delay: true
hosts:
  router.local: 192.168.1.1
sniffer:
  enable: true
proxies:
  - name: only-node
    type: ss
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        assert_eq!(merge.steps.len(), 1);
        assert!(matches!(merge.steps[0].op, PipelineOp::RawYaml(_)));

        let applied = apply_merge(&source, &merge).unwrap();
        assert_eq!(applied["tcp-concurrent"], true);
        assert_eq!(applied["unified-delay"], true);
        assert_eq!(applied["hosts"]["existing.local"], "10.0.0.1");
        assert_eq!(applied["hosts"]["router.local"], "192.168.1.1");
        assert_eq!(applied["sniffer"]["enable"], true);
        assert_eq!(applied["sniffer"]["parse-pure-ip"], true);
        assert_eq!(applied["proxies"].as_sequence().unwrap().len(), 1);
        assert_eq!(applied["proxies"][0]["name"], "only-node");
    }

    #[test]
    fn parse_merge_yaml_rejects_reserved_and_protected_keys_in_clash_format() {
        for reserved_yaml in [
            "external-controller: 0.0.0.0:9090\n",
            "external-controller-unix: /tmp/evil.sock\n",
            "external-controller-tls: 0.0.0.0:9443\n",
            "secret: stolen\n",
        ] {
            let err = parse_merge_yaml(reserved_yaml).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::InvalidInput,
                "reserved Clash key must be rejected: {reserved_yaml}"
            );
        }

        // Agent validation strictly blocks protected network/core keys in Format B too.
        let directory = TestDir::new("clash-agent-restricted");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mode: rule\nmixed-port: 7890\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        for blocked_yaml in [
            "mixed-port: 9999\n",
            "dns:\n  enable: true\n",
            "tun:\n  enable: true\n",
            "listeners:\n  - name: l1\n    type: mixed\n    port: 7899\n",
            "sniffer:\n  enable: true\n",
        ] {
            let global_err = store.validate_agent_merge_update(blocked_yaml).unwrap_err();
            assert_eq!(
                global_err.code,
                ErrorCode::PermissionDenied,
                "agent global merge must reject protected Clash key: {blocked_yaml}"
            );
            let profile_err = store
                .validate_agent_profile_merge_update(&id, blocked_yaml, "test")
                .unwrap_err();
            assert_eq!(
                profile_err.code,
                ErrorCode::PermissionDenied,
                "agent profile merge must reject protected Clash key: {blocked_yaml}"
            );
        }

        // Safe allowlisted keys in Format B pass agent validation.
        store
            .validate_agent_merge_update(
                "tcp-concurrent: true\nrules:\n  - DOMAIN,shop.example.net,DIRECT\n",
            )
            .unwrap();
        store
            .validate_agent_profile_merge_update(
                &id,
                "prepend-rules:\n  - DOMAIN,shop.example.net,DIRECT\n",
                "test",
            )
            .unwrap();
    }

    #[test]
    fn parse_merge_yaml_rejects_legacy_format_a_and_accepts_pipeline_v1() {
        let format_a = r#"
rules:
  - key: mode
    op: override
    value: global
"#;
        assert_eq!(
            parse_merge_yaml(format_a).unwrap_err().code,
            ErrorCode::ValidationFailed
        );

        let mixed_multi_key = r#"
tcp-concurrent: true
rules:
  - key: mode
    op: override
    value: global
"#;
        assert_eq!(
            parse_merge_yaml(mixed_multi_key).unwrap_err().code,
            ErrorCode::ValidationFailed
        );

        let non_string_rule = "rules:\n  - 12345\n";
        assert_eq!(
            parse_merge_yaml(non_string_rule).unwrap_err().code,
            ErrorCode::ValidationFailed
        );

        let structured = r#"
version: 1
steps:
  - id: stp-mode
    name: Mode
    enabled: true
    op: raw-yaml
    with:
      yaml: |
        mode: global
  - id: stp-rules
    name: Prepend
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,structured.example,DIRECT
"#;
        let parsed = parse_merge_yaml(structured).unwrap();
        assert_eq!(parsed.steps.len(), 2);
        assert!(matches!(parsed.steps[0].op, PipelineOp::RawYaml(_)));
        assert!(matches!(parsed.steps[1].op, PipelineOp::PrependRules(_)));
    }

    #[test]
    fn redact_merge_yaml_str_redacts_secrets_in_clash_format() {
        let clash_yaml = r#"
prepend-proxies:
  - name: hk-ss
    type: ss
    server: 1.2.3.4
    port: 8388
    cipher: aes-256-gcm
    password: CLASH_SS_PASSWORD_999
  - name: hk-vless
    type: vless
    server: 5.6.7.8
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    reality-opts:
      public-key: REALITY_PUBKEY_XYZ
      short-id: deadbeef
proxy-providers:
  sub1:
    type: http
    url: https://sub.example.com/get?token=CLASH_SUB_TOKEN_777
authentication:
  - "alice:CLASH_AUTH_PASS_888"
rules:
  - DOMAIN,shop.example.net,DIRECT
"#;
        let redacted =
            redact_merge_yaml_str(clash_yaml, "RUNTIME_SECRET_000", &[], 65_536).unwrap();
        for secret in [
            "CLASH_SS_PASSWORD_999",
            "11111111-2222-3333-4444-555555555555",
            "REALITY_PUBKEY_XYZ",
            "deadbeef",
            "CLASH_SUB_TOKEN_777",
            "CLASH_AUTH_PASS_888",
        ] {
            assert!(
                !redacted.contains(secret),
                "Clash merge secret '{secret}' leaked: {redacted}"
            );
        }
        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("DOMAIN,shop.example.net,DIRECT"));
        assert_eq!(
            redact_merge_yaml_str("# comment only\n", "", &[], 65_536).unwrap(),
            ""
        );
    }

    #[test]
    fn upsert_and_remove_pinned_rule_round_trip_on_clash_format_yaml() {
        let source = source_value("tcp-concurrent: false\nrules:\n  - MATCH,PROXY\n");
        let clash_yaml = r#"
tcp-concurrent: true
rules:
  - DOMAIN,shop.example.net,DIRECT
"#;
        let after_pin = upsert_pinned_rule(clash_yaml, "DOMAIN,api.github.com,PROXY").unwrap();
        let parsed = parse_merge_yaml(&after_pin).unwrap();
        let applied = apply_merge(&source, &parsed).unwrap();
        assert_eq!(applied["tcp-concurrent"], true);
        let rules: Vec<&str> = applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "DOMAIN,api.github.com,PROXY",
                "DOMAIN,shop.example.net,DIRECT",
                "MATCH,PROXY",
            ]
        );

        // Re-pinning shop.example.net to PROXY places it at index 0 inside verge-pinned-routes
        // without mutating the user's raw-yaml step, so PROXY wins ahead of DIRECT.
        let replaced = upsert_pinned_rule(&after_pin, "DOMAIN,shop.example.net,PROXY").unwrap();
        let replaced_applied = apply_merge(&source, &parse_merge_yaml(&replaced).unwrap()).unwrap();
        let replaced_rules: Vec<&str> = replaced_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(replaced_rules[0], "DOMAIN,shop.example.net,PROXY");
        assert_eq!(replaced_rules[1], "DOMAIN,api.github.com,PROXY");

        // Removing a pinned rule from verge-pinned-routes preserves raw-yaml overrides untouched.
        let after_remove =
            remove_pinned_rule_identity(&replaced, "DOMAIN,shop.example.net,PROXY").unwrap();
        let removed_parsed = parse_merge_yaml(&after_remove).unwrap();
        let removed_applied = apply_merge(&source, &removed_parsed).unwrap();
        assert_eq!(removed_applied["tcp-concurrent"], true);
        let removed_rules: Vec<&str> = removed_applied["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            removed_rules,
            vec![
                "DOMAIN,api.github.com,PROXY",
                "DOMAIN,shop.example.net,DIRECT",
                "MATCH,PROXY",
            ]
        );
    }

    #[test]
    fn parse_merge_yaml_orders_base_keys_before_prepend_and_append_directives() {
        let source = source_value(
            "proxies:\n  - name: sub-node\n    type: ss\nproxy-groups:\n  - name: OLD_GROUP\n    type: select\n    proxies: [sub-node]\n",
        );
        let clash_yaml = r#"
prepend-proxies:
  - name: first-node
    type: ss
append-proxies:
  - name: last-node
    type: ss
proxies:
  - name: base-node
    type: ss
prepend-proxy-groups:
  - name: TOP_GROUP
    type: select
    proxies: [first-node]
proxy-groups:
  - name: MAIN_GROUP
    type: select
    proxies: [base-node]
"#;
        let merge = parse_merge_yaml(clash_yaml).unwrap();
        let applied = apply_merge(&source, &merge).unwrap();

        let proxy_names: Vec<&str> = applied["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|p| p.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(proxy_names, vec!["first-node", "base-node", "last-node"]);

        let group_names: Vec<&str> = applied["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|g| g.get("name").and_then(serde_yaml::Value::as_str))
            .collect();
        assert_eq!(group_names, vec!["TOP_GROUP", "MAIN_GROUP"]);
    }

    #[test]
    fn global_and_profile_merge_toggles_preserve_drafts_and_skip_compilation() {
        let dir = TestDir::new("merge-enable-toggles");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mixed-port: 7897\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&id).unwrap();

        // Save non-empty Global Merge and Profile Merge -> enabled by default for backwards compatibility.
        store
            .set_merge_yaml("prepend-rules:\n  - DOMAIN,global.example,DIRECT\n")
            .unwrap();
        store
            .set_profile_merge_yaml(&id, "prepend-rules:\n  - DOMAIN,profile.example,DIRECT\n")
            .unwrap();
        assert!(store.global_merge_enabled());
        assert!(store.profile_merge_enabled(&id));
        let both_on = store.merged_yaml(&id).unwrap();
        assert!(both_on.contains("DOMAIN,global.example,DIRECT"));
        assert!(both_on.contains("DOMAIN,profile.example,DIRECT"));

        // Disabling Global Merge skips it in compiled output & runtime while preserving merge.yaml draft.
        store.set_merge_enabled(false).unwrap();
        assert!(!store.global_merge_enabled());
        assert!(
            store
                .merge_yaml()
                .unwrap()
                .contains("DOMAIN,global.example,DIRECT")
        );
        let global_off = store.merged_yaml(&id).unwrap();
        assert!(!global_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(global_off.contains("DOMAIN,profile.example,DIRECT"));
        let runtime_path = store
            .materialize_runtime(&id, "127.0.0.1:9090".parse().unwrap(), "sec")
            .unwrap();
        let runtime_yaml = fs::read_to_string(&runtime_path).unwrap();
        assert!(!runtime_yaml.contains("DOMAIN,global.example,DIRECT"));
        assert!(runtime_yaml.contains("DOMAIN,profile.example,DIRECT"));

        // Disabling Profile Merge skips it too while preserving profile-merges/<id>.yaml draft.
        store.set_profile_merge_enabled(&id, false).unwrap();
        assert!(!store.profile_merge_enabled(&id));
        assert!(
            store
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("DOMAIN,profile.example,DIRECT")
        );
        let both_off = store.merged_yaml(&id).unwrap();
        assert!(!both_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(!both_off.contains("DOMAIN,profile.example,DIRECT"));

        // Disabled state persists across reopen while keeping drafts intact.
        let mut reopened = FileProfileStore::open(&dir.0).unwrap();
        assert!(!reopened.global_merge_enabled());
        assert!(!reopened.profile_merge_enabled(&id));
        assert!(
            reopened
                .merge_yaml()
                .unwrap()
                .contains("DOMAIN,global.example,DIRECT")
        );
        assert!(
            reopened
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("DOMAIN,profile.example,DIRECT")
        );
        let reopened_off = reopened.merged_yaml(&id).unwrap();
        assert!(!reopened_off.contains("DOMAIN,global.example,DIRECT"));
        assert!(!reopened_off.contains("DOMAIN,profile.example,DIRECT"));

        // Re-enabling immediately re-applies both preserved drafts without re-saving YAML.
        reopened.set_merge_enabled(true).unwrap();
        reopened.set_profile_merge_enabled(&id, true).unwrap();
        let restored = reopened.merged_yaml(&id).unwrap();
        assert!(restored.contains("DOMAIN,global.example,DIRECT"));
        assert!(restored.contains("DOMAIN,profile.example,DIRECT"));
    }

    #[test]
    fn manifest_v2_clean_break_rejects_v1_removed_aliases_and_ignores_legacy_layout() {
        // Fresh store persists MANIFEST_VERSION (v2).
        let fresh = TestDir::new("manifest-v2-write");
        let mut store = FileProfileStore::open(&fresh.0).unwrap();
        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        let manifest_path = DataPaths::new(&fresh.0).profiles_manifest_file();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(saved["version"], MANIFEST_VERSION);

        // Old v1 manifest (even with v1-only aliases and legacy profile fields) fails
        // with an explicit version mismatch error instead of a serde schema error.
        let v1_dir = TestDir::new("manifest-v1-reject");
        let v1_path = DataPaths::new(&v1_dir.0).profiles_manifest_file();
        fs::create_dir_all(v1_path.parent().unwrap()).unwrap();
        fs::write(
            &v1_path,
            r#"{
                "version": 1,
                "selected": null,
                "global_merge_enabled": true,
                "profile_merge_enabled": { "legacy": true },
                "profiles": [{
                    "id": "legacy",
                    "name": "Legacy",
                    "source": { "type": "local" },
                    "composed": { "fixed_nodes": [] },
                    "update_policy": { "type": "manual" },
                    "updated_at": 1000,
                    "next_update_at": null
                }]
            }"#,
        )
        .unwrap();
        let v1_err = FileProfileStore::open(&v1_dir.0).unwrap_err();
        assert_eq!(v1_err.code, ErrorCode::StorageFailed);
        assert!(
            v1_err
                .message
                .contains("unsupported profile manifest version: 1"),
            "unexpected error: {}",
            v1_err.message
        );
        assert!(v1_err.message.contains("expected 2"));

        // Unknown future version fails with an explicit version error.
        fs::write(
            &v1_path,
            r#"{ "version": 99, "selected": null, "profiles": [] }"#,
        )
        .unwrap();
        let future_err = FileProfileStore::open(&v1_dir.0).unwrap_err();
        assert_eq!(future_err.code, ErrorCode::StorageFailed);
        assert!(
            future_err
                .message
                .contains("unsupported profile manifest version: 99")
        );

        // Recognized v2 manifest tolerantly ignores unknown/removed fields (without migrating them).
        for extra_field_json in [
            r#"{ "version": 2, "selected": null, "profiles": [], "global_merge_enabled": true }"#,
            r#"{ "version": 2, "selected": null, "profiles": [], "profile_merge_enabled": { "daily": false } }"#,
        ] {
            fs::write(&v1_path, extra_field_json).unwrap();
            let store = FileProfileStore::open(&v1_dir.0).unwrap();
            assert!(store.manifest.global_pipeline_enabled.is_none());
            assert!(store.manifest.profile_pipeline_enabled.is_empty());
        }

        // Legacy root-level files/directories are NOT scanned or migrated when profiles/profiles.json is absent.
        let legacy_layout = TestDir::new("manifest-no-legacy-scan");
        fs::write(
            legacy_layout.0.join("profiles.json"),
            r#"{ "version": 1, "selected": "old", "profiles": [] }"#,
        )
        .unwrap();
        fs::write(legacy_layout.0.join("merge.yaml"), "mode: global\n").unwrap();
        fs::create_dir_all(legacy_layout.0.join("profile-merges")).unwrap();
        fs::write(
            legacy_layout.0.join("profile-merges").join("old.yaml"),
            "mode: direct\n",
        )
        .unwrap();
        fs::create_dir_all(legacy_layout.0.join("profiles")).unwrap();
        fs::write(
            legacy_layout.0.join("profiles").join("flat.yaml"),
            "mode: rule\n",
        )
        .unwrap();
        let opened = FileProfileStore::open(&legacy_layout.0).unwrap();
        assert!(opened.list().is_empty());
        assert!(opened.selected().is_none());
        assert_eq!(opened.merge(), &PipelineConfig::default());
        assert!(
            !DataPaths::new(&legacy_layout.0)
                .profiles_manifest_file()
                .exists()
        );
    }

    #[test]
    fn import_rolls_back_disk_and_manifest_on_lock_or_manifest_failure() {
        let dir = TestDir::new("import-rollback");
        let paths = DataPaths::new(&dir.0);
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        // A pre-existing untracked directory must survive a failed import.
        let lock_fail_id = ProfileId::parse("lock-fail").unwrap();
        fs::create_dir_all(paths.profile_dir(lock_fail_id.as_str())).unwrap();
        let existing = paths.profile_source_file(lock_fail_id.as_str());
        fs::write(&existing, "mode: global").unwrap();
        let err = store
            .import(profile("lock-fail", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read_to_string(existing).unwrap(), "mode: global");
        assert!(store.list().is_empty());
        assert!(store.profile_instance_meta(&lock_fail_id).is_none());

        // 2) Failure while saving profiles.json removes newly created profile dir and restores manifest.
        let manifest_path = paths.profiles_manifest_file();
        fs::create_dir_all(&manifest_path).unwrap();
        let manifest_fail_id = ProfileId::parse("manifest-fail").unwrap();
        let err = store
            .import(
                profile("manifest-fail", UpdatePolicy::Manual),
                "mode: rule\n",
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert!(!paths.profile_dir(manifest_fail_id.as_str()).exists());
        assert!(store.list().is_empty());
        assert!(store.profile_instance_meta(&manifest_fail_id).is_none());
    }

    #[test]
    fn replace_yaml_rolls_back_previous_source_lock_and_manifest_on_failure() {
        let dir = TestDir::new("replace-yaml-rollback");
        let paths = DataPaths::new(&dir.0);
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Interval { seconds: 60 }),
                "mode: rule\n",
            )
            .unwrap();

        let source_path = paths.profile_source_file(id.as_str());
        let previous_path = paths.profile_previous_file(id.as_str());
        let lock_path = paths.profile_lock_file(id.as_str());
        let manifest_path = paths.profiles_manifest_file();
        let orig_lock = fs::read(&lock_path).unwrap();
        let orig_profile = store.list()[0].clone();

        // 1) next_run overflow must fail before touching any file on disk.
        let overflow_err = store
            .replace_yaml(&id, "mode: global\n", i64::MAX)
            .unwrap_err();
        assert_eq!(overflow_err.code, ErrorCode::InvalidInput);
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "mode: rule\n");
        assert!(!previous_path.exists());
        assert_eq!(fs::read(&lock_path).unwrap(), orig_lock);
        assert_eq!(store.list()[0], orig_profile);

        // 2) First-update manifest save failure must remove newly written previous.yaml and restore source/lock/manifest.
        let saved_manifest = fs::read(&manifest_path).unwrap();
        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        let err = store
            .replace_yaml(&id, "mode: global\n", 2_000)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "mode: rule\n");
        assert!(!previous_path.exists());
        assert_eq!(fs::read(&lock_path).unwrap(), orig_lock);
        assert_eq!(store.list()[0], orig_profile);

        // 3) Second-update manifest save failure must restore prior previous.yaml (not leave it overwritten).
        fs::remove_dir(&manifest_path).unwrap();
        fs::write(&manifest_path, &saved_manifest).unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();
        let v2_lock = fs::read(&lock_path).unwrap();
        let v2_profile = store.list()[0].clone();
        assert_eq!(fs::read_to_string(&previous_path).unwrap(), "mode: rule\n");

        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        let err = store
            .replace_yaml(&id, "mode: direct\n", 3_000)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read_to_string(&previous_path).unwrap(), "mode: rule\n");
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "mode: global\n");
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(store.list()[0], v2_profile);
    }

    #[test]
    fn rollback_to_last_good_restores_source_lock_and_manifest_on_failure() {
        let dir = TestDir::new("rollback-last-good-failure");
        let paths = DataPaths::new(&dir.0);
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Interval { seconds: 60 }),
                "mode: rule\n",
            )
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();

        let source_path = paths.profile_source_file(id.as_str());
        let previous_path = paths.profile_previous_file(id.as_str());
        let lock_path = paths.profile_lock_file(id.as_str());
        let manifest_path = paths.profiles_manifest_file();
        let v2_lock = fs::read(&lock_path).unwrap();
        let v2_profile = store.list()[0].clone();

        // 1) next_run overflow fails before modifying source.yaml, lock.json, or manifest.
        let overflow_err = store.rollback_to_last_good(&id, i64::MAX).unwrap_err();
        assert_eq!(overflow_err.code, ErrorCode::InvalidInput);
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "mode: global\n");
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(store.list()[0], v2_profile);

        // 2) Manifest save failure restores source.yaml, lock.json, and in-memory manifest, leaving previous.yaml intact.
        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        let err = store.rollback_to_last_good(&id, 3_000).unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read_to_string(&source_path).unwrap(), "mode: global\n");
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(fs::read_to_string(&previous_path).unwrap(), "mode: rule\n");
        assert_eq!(store.list()[0], v2_profile);
    }

    #[test]
    fn normal_profile_persistence_does_not_read_unrelated_runtime_artifact() {
        let dir = TestDir::new("skip-runtime-read");
        let paths = DataPaths::new(&dir.0);
        let id = ProfileId::parse("daily").unwrap();
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        // Placing a directory at runtime-config.yaml guarantees any accidental fs::read fails with EISDIR.
        fs::create_dir_all(paths.runtime_config_yaml()).unwrap();

        store
            .import(profile("daily", UpdatePolicy::Manual), "mode: rule\n")
            .unwrap();
        store.replace_yaml(&id, "mode: global\n", 2_000).unwrap();
        store.rollback_to_last_good(&id, 2_001).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), "mode: rule\n");
        assert!(paths.runtime_config_yaml().is_dir());
    }

    #[test]
    fn restore_nodes_reports_all_references_including_disabled_steps() {
        let dir = TestDir::new("restore-guard");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let input =
            UpsertManualNodeInput::from(parse_proxy_uri("socks5://192.0.2.1:1080").unwrap());
        let nodes = store
            .upsert_manual_nodes_batch(vec![input.clone(), input], None, 10)
            .unwrap();
        store
            .set_merge_yaml(&format!(
                "version: 1
steps:
  - id: active
    name: Active
    op: proxy-node
    with: {{target: {{node-id: '{}'}}}}
  - id: inactive
    name: Inactive
    enabled: false
    op: proxy-node
    with: {{target: {{node-id: '{}'}}}}",
                nodes[0].node_id, nodes[1].node_id,
            ))
            .unwrap();
        let error = store
            .restore_nodes_contents(Vec::new(), Vec::new())
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains("disabled"));
        for node in &nodes {
            assert!(error.message.contains(&node.node_id));
        }
        assert_eq!(store.nodes().list(), nodes);
    }

    #[test]
    fn node_indices_follow_deletion_restore_rollback_and_reopen() {
        let dir = TestDir::new("node-indices");
        let paths = DataPaths::new(&dir.0);
        let mut store = NodeStore::open(&paths).unwrap();
        let input =
            UpsertManualNodeInput::from(parse_proxy_uri("socks5://192.0.2.1:1080").unwrap());
        let nodes = store
            .upsert_batch(vec![input.clone(), input], None, 10)
            .unwrap();
        let hidden = "sub:daily:abcdef01";
        store.set_ref_hidden(hidden, true, None).unwrap();
        let snapshot = store.snapshot_file();
        let original = store.clone();
        store.delete(&nodes[0].node_id, &[], None).unwrap();
        assert_eq!(store.get(&nodes[1].node_id), Some(&nodes[1]));
        assert_eq!(original.get(&nodes[0].node_id), Some(&nodes[0]));

        let mut reversed = nodes.clone();
        reversed.reverse();
        store.restore_contents(reversed, Vec::new()).unwrap();
        assert_eq!(store.get(&nodes[0].node_id), Some(&nodes[0]));
        assert!(!store.is_ref_hidden(hidden));
        store.rollback_file(snapshot).unwrap();
        for current in [store, NodeStore::open(&paths).unwrap()] {
            assert!(current.is_ref_hidden(hidden));
            for node in &nodes {
                assert_eq!(current.get(&node.node_id), Some(node));
            }
        }
    }

    #[test]
    fn unified_pool_node_ids_persist_reconcile_exclude_composed_and_resolve_everywhere() {
        let dir = TestDir::new("unified-pool-ids");
        let paths = DataPaths::new(&dir.0);
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        let manual = store
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Manual-Exit".into()),
                    hidden: None,
                    tags: None,
                    proxy: serde_yaml::from_str(
                        "type: socks5\nserver: 198.51.100.9\nport: 1080\npassword: manual-secret\n",
                    )
                    .unwrap(),
                },
                None,
                100,
            )
            .unwrap();
        assert!(is_valid_node_id(&manual.node_id));

        let sub_id = ProfileId::parse("airport").unwrap();
        let sub_v1 = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "hk-secret"
  - name: "JP-Old"
    type: socks5
    server: 198.51.100.2
    port: 1080
    password: "jp-secret"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.3
    port: 8388
    cipher: aes-128-gcm
    password: "us-v1"
"#;
        store
            .import(profile("airport", UpdatePolicy::Manual), sub_v1)
            .unwrap();

        let sub_entries_v1 = store.subscription_nodes(Some(&sub_id)).unwrap();
        assert_eq!(sub_entries_v1.len(), 3);
        let hk_v1 = sub_entries_v1.iter().find(|e| e.name == "HK-Stay").unwrap();
        let jp_v1 = sub_entries_v1.iter().find(|e| e.name == "JP-Old").unwrap();
        let us_v1 = sub_entries_v1
            .iter()
            .find(|e| e.name == "US-Rotate")
            .unwrap();
        for entry in [&hk_v1, &jp_v1, &us_v1] {
            assert!(is_valid_node_id(&entry.node_id));
            assert_eq!(entry.node_ref, format!("sub:airport:{}", entry.node_id));
            assert_ne!(entry.node_id, manual.node_id);
        }

        // Composed profile must be excluded from subscription_nodes, pool_proxies, lock node_ids, and node_yaml.
        let composed_id = ProfileId::parse("composed-main").unwrap();
        let composed_profile = Profile::new(
            composed_id.clone(),
            "Composed Main",
            ProfileSource::Composed,
            UpdatePolicy::Manual,
            100,
            None,
        )
        .unwrap();
        store
            .import(
                composed_profile,
                "proxies:\n  - name: Composed-Node\n    type: ss\n    server: 203.0.113.9\n    port: 8388\n    cipher: aes-128-gcm\n    password: c\n",
            )
            .unwrap();
        assert!(
            store
                .subscription_nodes(Some(&composed_id))
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .profile_lock(&composed_id)
                .unwrap()
                .unwrap()
                .node_ids
                .is_empty()
        );
        assert_eq!(
            store
                .node_yaml(
                    &format!("sub:{}:12345678", composed_id.as_str()),
                    "Composed-Node"
                )
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );

        // pool_proxies returns manual + non-Composed subscription nodes (all with `name`), excluding Composed.
        let pool = store.pool_proxies().unwrap();
        assert_eq!(pool.len(), 4);
        assert_eq!(
            pool[&manual.node_id]
                .get("name")
                .and_then(serde_yaml::Value::as_str),
            Some("Manual-Exit")
        );
        assert_eq!(
            pool[&jp_v1.node_id]
                .get("name")
                .and_then(serde_yaml::Value::as_str),
            Some("JP-Old")
        );
        assert!(!pool.values().any(|m| {
            m.get("name").and_then(serde_yaml::Value::as_str) == Some("Composed-Node")
        }));

        // Hide both manual and subscription nodes via unified node_id and verify persistence across rename & restart.
        let (sub_ref_hidden, sub_changed) = store
            .set_pool_node_hidden(&jp_v1.node_id, true, None, 150)
            .unwrap();
        assert_eq!(sub_ref_hidden, jp_v1.node_ref);
        assert!(sub_changed);
        let (manual_ref, changed) = store
            .set_pool_node_hidden(&manual.node_id, true, None, 150)
            .unwrap();
        assert_eq!(manual_ref, format!("manual:{}", manual.node_id));
        assert!(changed);

        // Plaintext reveal works for manual, subscription refs, and bare 8-char node IDs.
        let manual_yaml = store
            .node_yaml(&format!("manual:{}", manual.node_id), "Manual-Exit")
            .unwrap();
        assert!(manual_yaml.contains("manual-secret"));
        let jp_yaml = store.node_yaml(&jp_v1.node_ref, "JP-Old").unwrap();
        assert!(jp_yaml.contains("jp-secret"));
        let jp_bare_yaml = store.node_yaml(&jp_v1.node_id, "").unwrap();
        assert!(jp_bare_yaml.contains("jp-secret"));

        // Refresh subscription: HK unchanged, JP uniquely renamed, US password rotated.
        let sub_v2 = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "hk-secret"
  - name: "JP-Renamed"
    type: socks5
    server: 198.51.100.2
    port: 1080
    password: "jp-secret"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.3
    port: 8388
    cipher: aes-128-gcm
    password: "us-v2"
"#;
        store.replace_yaml(&sub_id, sub_v2, 200).unwrap();

        // Reopen store (restart) and verify IDs & hidden state survived intact.
        let mut reopened = FileProfileStore::open(&dir.0).unwrap();
        let sub_entries_v2 = reopened.subscription_nodes(Some(&sub_id)).unwrap();
        let hk_v2 = sub_entries_v2.iter().find(|e| e.name == "HK-Stay").unwrap();
        let jp_v2 = sub_entries_v2
            .iter()
            .find(|e| e.name == "JP-Renamed")
            .unwrap();
        let us_v2 = sub_entries_v2
            .iter()
            .find(|e| e.name == "US-Rotate")
            .unwrap();
        assert_eq!(hk_v2.node_id, hk_v1.node_id);
        assert_eq!(jp_v2.node_id, jp_v1.node_id);
        assert!(jp_v2.hidden);
        assert_ne!(us_v2.node_id, us_v1.node_id);
        // Plaintext reveal still works on renamed node using the preserved sub:<profile>:<id> ref.
        assert!(
            reopened
                .node_yaml(&jp_v2.node_ref, "JP-Old")
                .unwrap()
                .contains("jp-secret")
        );
        // Old rotated node_ref fails closed.
        assert_eq!(
            reopened
                .node_yaml(&us_v1.node_ref, "US-Rotate")
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );

        // Pipeline `proxy-node` `target.node-id` resolves BOTH manual and subscription nodes.
        let target_id = ProfileId::parse("consumer").unwrap();
        reopened
            .import(
                profile("consumer", UpdatePolicy::Manual),
                "mode: rule\nproxies: []\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\n",
            )
            .unwrap();
        let pipeline_yaml = format!(
            "version: 1\nsteps:\n  - id: add-manual\n    name: Add Manual\n    op: proxy-node\n    with:\n      target:\n        node-id: '{}'\n      groups: [PROXY]\n  - id: add-sub\n    name: Add Sub\n    op: proxy-node\n    with:\n      target:\n        node-id: '{}'\n      groups: [PROXY]\n",
            manual.node_id, jp_v2.node_id
        );
        reopened
            .set_profile_merge_yaml(&target_id, &pipeline_yaml)
            .unwrap();
        let compiled = reopened.merged_yaml(&target_id).unwrap();
        assert!(compiled.contains("Manual-Exit"));
        assert!(compiled.contains("JP-Renamed"));
        assert!(compiled.contains("jp-secret"));

        // Failed refresh restores lock.json node_ids atomically.
        let lock_before_fail = fs::read(paths.profile_lock_file(sub_id.as_str())).unwrap();
        let manifest_path = paths.profiles_manifest_file();
        let saved_manifest = fs::read(&manifest_path).unwrap();
        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        assert!(
            reopened
                .replace_yaml(&sub_id, "proxies: []\n", 300)
                .is_err()
        );
        assert_eq!(
            fs::read(paths.profile_lock_file(sub_id.as_str())).unwrap(),
            lock_before_fail
        );
        fs::remove_dir(&manifest_path).unwrap();
        fs::write(&manifest_path, saved_manifest).unwrap();
    }

    #[test]
    fn active_pipeline_guards_cross_profile_refresh_and_delete_before_writing() {
        for global in [false, true] {
            let dir = TestDir::new("cross-profile-dependency");
            let mut store = FileProfileStore::open(&dir.0).unwrap();
            let source = ProfileId::parse("source").unwrap();
            let active = ProfileId::parse("active").unwrap();
            let yaml = "proxies:\n  - {name: Relay, type: socks5, server: 192.0.2.1, port: 1080}\n";
            store
                .import(profile("source", UpdatePolicy::Manual), yaml)
                .unwrap();
            store
                .import(profile("active", UpdatePolicy::Manual), "proxies: []\n")
                .unwrap();
            store.select(&active).unwrap();
            let node_id = store.profile_lock(&source).unwrap().unwrap().node_ids["Relay"].clone();
            let pipeline = format!(
                "version: 1\nsteps:\n  - id: relay\n    name: Relay\n    op: proxy-node\n    with: {{target: {{node-id: '{node_id}'}}}}\n"
            );
            if global {
                store.set_merge_yaml(&pipeline).unwrap();
            } else {
                store.set_profile_merge_yaml(&active, &pipeline).unwrap();
            }

            // A unique rename preserves the ID and must not block the refresh.
            let renamed = yaml.replace("Relay", "Renamed");
            store.replace_yaml(&source, &renamed, 2_000).unwrap();
            let lock = store.profile_lock(&source).unwrap().unwrap();
            assert_eq!(lock.node_ids["Renamed"], node_id);
            for error in [
                store
                    .replace_yaml(&source, &renamed.replace("1080", "1081"), 3_000)
                    .unwrap_err(),
                store
                    .replace_yaml(&source, "proxies: []\n", 3_000)
                    .unwrap_err(),
                store.delete(&source).unwrap_err(),
            ] {
                assert_eq!(error.code, ErrorCode::Conflict);
                assert!(error.message.contains(&node_id));
            }
            let mut store = FileProfileStore::open(&dir.0).unwrap();
            assert_eq!(store.selected(), Some(&active));
            assert_eq!(store.yaml(&source).unwrap(), renamed);
            assert_eq!(store.profile_lock(&source).unwrap().unwrap(), lock);
            assert_eq!(
                fs::read_to_string(store.snapshot_path(&source)).unwrap(),
                yaml
            );
            assert!(store.merged_yaml(&active).unwrap().contains("Renamed"));

            if global {
                store.set_merge_enabled(false).unwrap();
            } else {
                store.set_profile_merge_enabled(&active, false).unwrap();
            }
            store.delete(&source).unwrap();
            assert!(store.merged_yaml(&active).is_ok());
        }
    }

    #[test]
    fn active_pipeline_allows_optional_disabled_and_inactive_cross_profile_references() {
        let dir = TestDir::new("optional-cross-profile");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let source = ProfileId::parse("source").unwrap();
        let active = ProfileId::parse("active").unwrap();
        let yaml = "proxies:\n  - {name: Relay, type: socks5, server: 192.0.2.1, port: 1080}\n";
        store
            .import(profile("source", UpdatePolicy::Manual), yaml)
            .unwrap();
        store
            .import(profile("active", UpdatePolicy::Manual), "proxies: []\n")
            .unwrap();
        let node_id = store.profile_lock(&source).unwrap().unwrap().node_ids["Relay"].clone();
        let optional = format!(
            "version: 1\nsteps:\n  - id: relay\n    name: Relay\n    on-missing: warn\n    op: proxy-node\n    with: {{target: {{node-id: '{node_id}'}}}}\n"
        );
        store.set_profile_merge_yaml(&source, &optional).unwrap();
        store.select(&source).unwrap();
        // A selected source still compiles its replacement against the old lock.
        assert_eq!(
            store
                .replace_yaml(&source, "proxies: []\n", 2_000)
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        store
            .set_profile_merge_yaml(
                &source,
                &optional.replace("on-missing: warn", "on-missing: error"),
            )
            .unwrap();
        store.select(&active).unwrap();
        store.set_profile_merge_yaml(&active, &optional).unwrap();
        store
            .set_merge_yaml(&optional.replace("on-missing: warn", "enabled: false"))
            .unwrap();
        store.replace_yaml(&source, "proxies: []\n", 3_000).unwrap();
        assert!(store.merged_yaml(&active).is_ok());
        store.delete(&source).unwrap();
    }

    #[test]
    fn startup_open_backfills_legacy_and_missing_locks_idempotently() {
        let dir = TestDir::new("startup-backfill-locks");
        let paths = DataPaths::new(&dir.0);
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        let manual = store
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Manual-Exit".into()),
                    hidden: None,
                    tags: None,
                    proxy: serde_yaml::from_str(
                        "type: socks5\nserver: 198.51.100.9\nport: 1080\npassword: manual-secret\n",
                    )
                    .unwrap(),
                },
                None,
                100,
            )
            .unwrap();

        let legacy_id = ProfileId::parse("legacy-dog").unwrap();
        let legacy_yaml = r#"
proxies:
  - name: "Legacy-A"
    type: ss
    server: 198.51.100.11
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
  - name: "Legacy-B"
    type: socks5
    server: 198.51.100.12
    port: 1080
    password: "p2"
"#;
        store
            .import(profile("legacy-dog", UpdatePolicy::Manual), legacy_yaml)
            .unwrap();

        let partial_id = ProfileId::parse("partial-sub").unwrap();
        let partial_yaml = r#"
proxies:
  - name: "Keep-Me"
    type: ss
    server: 198.51.100.21
    port: 8388
    cipher: aes-128-gcm
    password: "p3"
  - name: "Missing-Me"
    type: socks5
    server: 198.51.100.22
    port: 1080
    password: "p4"
"#;
        store
            .import(profile("partial-sub", UpdatePolicy::Manual), partial_yaml)
            .unwrap();
        let original_keep_id = store
            .profile_lock(&partial_id)
            .unwrap()
            .unwrap()
            .node_ids
            .get("Keep-Me")
            .cloned()
            .unwrap();

        let missing_id = ProfileId::parse("missing-lock").unwrap();
        let missing_yaml = r#"
proxies:
  - name: "No-Lock-Node"
    type: ss
    server: 198.51.100.31
    port: 8388
    cipher: aes-128-gcm
    password: "p5"
"#;
        store
            .import(profile("missing-lock", UpdatePolicy::Manual), missing_yaml)
            .unwrap();

        // Simulate legacy v1 lock without `node_ids`, partially populated lock, and missing lock.
        let legacy_lock_json = serde_json::json!({
            "version": 1,
            "source_sha256": lock::sha256_hex(legacy_yaml.as_bytes()),
            "refreshed_at": 123,
        });
        fs::write(
            paths.profile_lock_file(legacy_id.as_str()),
            serde_json::to_vec(&legacy_lock_json).unwrap(),
        )
        .unwrap();

        let mut partial_ids = BTreeMap::new();
        partial_ids.insert("Keep-Me".to_owned(), original_keep_id.clone());
        let partial_lock =
            lock::ProfileLock::for_source_with_node_ids(partial_yaml.as_bytes(), 456, partial_ids);
        lock::save_profile_lock(&paths.profile_lock_file(partial_id.as_str()), &partial_lock)
            .unwrap();

        fs::remove_file(paths.profile_lock_file(missing_id.as_str())).unwrap();

        // Reopen triggers automatic startup backfill without aborting.
        let reopened = FileProfileStore::open(&dir.0).unwrap();

        let legacy_lock = reopened.profile_lock(&legacy_id).unwrap().unwrap();
        assert_eq!(legacy_lock.refreshed_at, 123);
        assert_eq!(legacy_lock.node_ids.len(), 2);
        assert!(legacy_lock.node_ids.contains_key("Legacy-A"));
        assert!(legacy_lock.node_ids.contains_key("Legacy-B"));

        let partial_lock_after = reopened.profile_lock(&partial_id).unwrap().unwrap();
        assert_eq!(partial_lock_after.refreshed_at, 456);
        assert_eq!(
            partial_lock_after
                .node_ids
                .get("Keep-Me")
                .map(String::as_str),
            Some(original_keep_id.as_str())
        );
        assert!(partial_lock_after.node_ids.contains_key("Missing-Me"));

        let missing_lock_after = reopened.profile_lock(&missing_id).unwrap().unwrap();
        assert_eq!(missing_lock_after.node_ids.len(), 1);
        assert!(missing_lock_after.node_ids.contains_key("No-Lock-Node"));

        // All backfilled IDs + manual node ID must be valid and globally unique.
        let all_sub = reopened.subscription_nodes(None).unwrap();
        assert_eq!(all_sub.len(), 5);
        let mut seen_ids = HashSet::new();
        assert!(seen_ids.insert(manual.node_id));
        for entry in &all_sub {
            assert!(is_valid_node_id(&entry.node_id));
            assert!(seen_ids.insert(entry.node_id.clone()));
        }

        // Second reopen is strictly idempotent.
        let reopened_again = FileProfileStore::open(&dir.0).unwrap();
        assert_eq!(
            reopened_again
                .profile_lock(&legacy_id)
                .unwrap()
                .unwrap()
                .node_ids,
            legacy_lock.node_ids
        );
        assert_eq!(
            reopened_again
                .profile_lock(&partial_id)
                .unwrap()
                .unwrap()
                .node_ids,
            partial_lock_after.node_ids
        );
        assert_eq!(
            reopened_again
                .profile_lock(&missing_id)
                .unwrap()
                .unwrap()
                .node_ids,
            missing_lock_after.node_ids
        );
    }

    #[test]
    fn build_profile_lock_fast_path_reconciles_partially_missing_node_ids() {
        let dir = TestDir::new("fast-path-partial-ids");
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        let id = ProfileId::parse("partial-fastpath").unwrap();
        let yaml = r#"
proxies:
  - name: "Node-A"
    type: ss
    server: 198.51.100.41
    port: 8388
    cipher: aes-128-gcm
    password: "pa"
  - name: "Node-B"
    type: socks5
    server: 198.51.100.42
    port: 1080
    password: "pb"
"#;
        store
            .import(profile("partial-fastpath", UpdatePolicy::Manual), yaml)
            .unwrap();

        let full_lock = store.profile_lock(&id).unwrap().unwrap();
        let node_a_id = full_lock.node_ids.get("Node-A").cloned().unwrap();

        let mut partial_ids = BTreeMap::new();
        partial_ids.insert("Node-A".to_owned(), node_a_id.clone());
        let partial_lock =
            lock::ProfileLock::for_source_with_node_ids(yaml.as_bytes(), 100, partial_ids);
        let partial_bytes = serde_json::to_vec(&partial_lock).unwrap();

        // Identical source bytes + matching source_sha256 + non-empty node_ids,
        // but Node-B is missing: fast-path MUST NOT skip reconcile.
        let rebuilt = store
            .build_profile_lock(
                &id,
                false,
                Some(yaml.as_bytes()),
                Some(&partial_bytes),
                yaml,
                200,
            )
            .unwrap();
        assert_eq!(rebuilt.node_ids.len(), 2);
        assert_eq!(
            rebuilt.node_ids.get("Node-A").map(String::as_str),
            Some(node_a_id.as_str())
        );
        let node_b_id = rebuilt
            .node_ids
            .get("Node-B")
            .expect("Node-B must be backfilled");
        assert!(is_valid_node_id(node_b_id));
        assert_ne!(node_b_id, &node_a_id);
    }

    #[test]
    fn startup_open_skips_oversized_lock_file_without_overwriting() {
        let dir = TestDir::new("startup-oversized-lock");
        let paths = DataPaths::new(&dir.0);
        let mut store = FileProfileStore::open(&dir.0).unwrap();

        let oversized_id = ProfileId::parse("oversized-lock").unwrap();
        let oversized_yaml = r#"
proxies:
  - name: "Too-Big"
    type: socks5
    server: 198.51.100.51
    port: 1080
    password: "p1"
"#;
        store
            .import(
                profile("oversized-lock", UpdatePolicy::Manual),
                oversized_yaml,
            )
            .unwrap();

        let healthy_id = ProfileId::parse("healthy-legacy").unwrap();
        let healthy_yaml = r#"
proxies:
  - name: "Backfill-Me"
    type: socks5
    server: 198.51.100.52
    port: 1080
    password: "p2"
"#;
        store
            .import(
                profile("healthy-legacy", UpdatePolicy::Manual),
                healthy_yaml,
            )
            .unwrap();

        // Pad a legacy lock.json with trailing whitespace past the 2 MiB bounded limit.
        let mut padded = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "source_sha256": lock::sha256_hex(oversized_yaml.as_bytes()),
            "refreshed_at": 100,
        }))
        .unwrap();
        padded.resize(lock::PROFILE_LOCK_FILE_LIMIT + 64, b' ');
        let oversized_lock_path = paths.profile_lock_file(oversized_id.as_str());
        fs::write(&oversized_lock_path, &padded).unwrap();

        // Give the sibling profile a normal legacy lock.json without `node_ids`.
        let healthy_lock = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "source_sha256": lock::sha256_hex(healthy_yaml.as_bytes()),
            "refreshed_at": 200,
        }))
        .unwrap();
        fs::write(paths.profile_lock_file(healthy_id.as_str()), healthy_lock).unwrap();

        // Startup must succeed, leave the oversized lock untouched, and still backfill siblings.
        let reopened = FileProfileStore::open(&dir.0).unwrap();
        assert_eq!(
            fs::metadata(&oversized_lock_path).unwrap().len() as usize,
            lock::PROFILE_LOCK_FILE_LIMIT + 64
        );
        assert!(lock::load_profile_lock(&oversized_lock_path).is_err());

        let healthy_after = reopened.profile_lock(&healthy_id).unwrap().unwrap();
        assert!(healthy_after.node_ids.contains_key("Backfill-Me"));
    }
}
