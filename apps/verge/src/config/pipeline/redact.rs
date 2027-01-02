//! Security guards, allowlists, placeholder restoration, and comment-stripped
//! redacted MCP projections for `pipeline.yaml` v1.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};

use super::{
    ChainProviderOp, JsOp, PipelineConfig, PipelineOp, PipelineStep, ProxyNodeOp, ProxyNodeTarget,
    RawYamlOp, UpsertGroupOp, parse_raw_yaml_mapping,
};
use crate::{
    config::{redact_yaml_value, unwrap_yaml_tagged, yaml_key_as_str},
    domain::{AppError, ErrorCode},
};

/// Top-level runtime controller/secret keys reserved exclusively for System Inject.
/// No user or agent may set these keys in `pipeline.yaml` (including `raw-yaml` or `js`).
pub const RESERVED_PIPELINE_KEYS: [&str; 5] = [
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "secret",
];

/// Top-level Mihomo keys that untrusted CLI/MCP Agent `raw-yaml` writes may add,
/// modify, or remove (12 keys; deprecated `global-client-fingerprint` is excluded).
pub const AGENT_ALLOWED_PIPELINE_KEYS: [&str; 12] = [
    "rules",
    "rule-providers",
    "proxy-groups",
    "proxies",
    "proxy-providers",
    "mode",
    "log-level",
    "tcp-concurrent",
    "unified-delay",
    "find-process-mode",
    "keep-alive-interval",
    "keep-alive-idle",
];

/// Effective compiled keys that must never change as a result of an agent pipeline write.
pub const PROTECTED_AGENT_NETWORK_KEYS: [&str; 33] = [
    "mixed-port",
    "port",
    "socks-port",
    "redir-port",
    "tproxy-port",
    "listeners",
    "tuic-server",
    "ss-config",
    "vmess-config",
    "bind-address",
    "allow-lan",
    "lan-allowed-ips",
    "lan-disallowed-ips",
    "authentication",
    "skip-auth-prefixes",
    "ipv6",
    "dns",
    "tun",
    "interface-name",
    "routing-mark",
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "external-controller-secret",
    "secret",
    "external-ui",
    "external-ui-url",
    "external-ui-name",
    "external-doh-server",
    "tls",
    "ebpf",
    "sniffer",
];

/// High-risk inbound/control-plane keys that agents must never introduce or mutate
/// on any profile (active or inactive).
pub const DANGEROUS_AGENT_INBOUND_CONTROL_KEYS: [&str; 14] = [
    "external-controller",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-tls",
    "external-controller-secret",
    "secret",
    "external-ui",
    "external-ui-url",
    "external-ui-name",
    "external-doh-server",
    "tuic-server",
    "ss-config",
    "vmess-config",
    "listeners",
];

/// Map a `raw-yaml` modifier key (`prepend-*` / `append-*`) to its effective
/// Mihomo top-level target key for allowlist checks.
pub fn raw_yaml_effective_target_key(key: &str) -> &str {
    match key {
        "prepend-rules" | "append-rules" => "rules",
        "prepend-proxies" | "append-proxies" => "proxies",
        "prepend-proxy-groups" | "append-proxy-groups" => "proxy-groups",
        other => other,
    }
}

/// Enforce untrusted Agent security policy on a `pipeline.yaml` update:
///
/// 1. `next` must pass full schema, path-scoping, and reserved-key validation
///    (including `op: js` `code` XOR `file`, 256 KiB limit, and safe relative path).
/// 2. Agents may add, modify, toggle, remove, and reorder `op: js` steps (`code` / `file`);
///    runtime execution remains gated by Boa 0.22 sandboxing, existing scripts-root path
///    scoping, and effective control-plane/network key invariants.
/// 3. In `op: raw-yaml` steps, Agents may only add, modify, toggle, or remove
///    keys whose effective target is in `AGENT_ALLOWED_PIPELINE_KEYS` (12 keys;
///    `global-client-fingerprint`, network/DNS/TUN/listener/controller keys are rejected).
///    Existing untouched user-authored restricted keys in `current` are preserved.
pub fn validate_agent_pipeline_update(
    current: &PipelineConfig,
    next: &PipelineConfig,
) -> Result<(), AppError> {
    next.validate()?;

    let current_restricted = collect_restricted_raw_yaml_entries(current)?;
    let next_restricted = collect_restricted_raw_yaml_entries(next)?;
    if current_restricted != next_restricted {
        let offending = first_differing_restricted_key(&current_restricted, &next_restricted);
        let detail = match offending {
            Some(key) => format!(
                "agent pipeline writes may only mutate allowlisted raw-yaml keys; key '{key}' is restricted"
            ),
            None => "agent pipeline writes may only mutate allowlisted raw-yaml keys; network, listener, DNS, TUN, and core settings are restricted".to_owned(),
        };
        return Err(AppError::new(ErrorCode::PermissionDenied, detail));
    }

    let current_restricted_inline = collect_restricted_inline_proxy_entries(current);
    let next_restricted_inline = collect_restricted_inline_proxy_entries(next);
    if current_restricted_inline != next_restricted_inline {
        let offending =
            first_differing_restricted_key(&current_restricted_inline, &next_restricted_inline);
        let detail = match offending {
            Some(key) => format!(
                "agent pipeline writes are not permitted to set or modify restricted key '{key}' inside proxy-node target.inline"
            ),
            None => "agent pipeline writes are not permitted to set or modify reserved or protected network keys inside proxy-node target.inline".to_owned(),
        };
        return Err(AppError::new(ErrorCode::PermissionDenied, detail));
    }

    // Preserve exact step index and relative step ordering around every restricted
    // step (`op: raw-yaml` touching non-allowlisted keys, or `op: proxy-node`
    // inline steps carrying user-authored restricted keys) so an Agent cannot alter
    // restricted-step execution semantics by reordering steps.
    let current_protected =
        collect_protected_step_positions(current, &current_restricted, &current_restricted_inline);
    let next_protected =
        collect_protected_step_positions(next, &next_restricted, &next_restricted_inline);
    if current_protected != next_protected {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            "agent pipeline writes are not permitted to reorder or shift restricted raw-yaml or inline proxy-node steps",
        ));
    }
    if !current_protected.is_empty() {
        let next_positions: HashMap<&str, usize> = next
            .steps
            .iter()
            .enumerate()
            .map(|(idx, step)| (step.id.as_str(), idx))
            .collect();
        for &(protected_idx, protected_id) in &current_protected {
            for (cur_idx, step) in current.steps.iter().enumerate() {
                let Some(&next_idx) = next_positions.get(step.id.as_str()) else {
                    continue;
                };
                if cur_idx.cmp(&protected_idx) != next_idx.cmp(&protected_idx) {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        format!(
                            "agent pipeline writes are not permitted to reorder step '{}' across protected step '{protected_id}'",
                            step.id
                        ),
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Verify that compiling an agent pipeline update did not alter any protected
/// network/DNS/TUN/controller key on the effective configuration.
pub fn ensure_protected_network_keys_unchanged(
    before: &serde_yaml::Value,
    after: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    for key in PROTECTED_AGENT_NETWORK_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        let before_val = before.as_mapping().and_then(|map| map.get(&yaml_key));
        let after_val = after.as_mapping().and_then(|map| map.get(&yaml_key));
        if before_val != after_val {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} would alter protected network setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

/// Verify that an agent pipeline update did not introduce or mutate any
/// high-risk inbound or control-plane key on the effective configuration.
pub fn ensure_no_dangerous_inbound_keys_mutated(
    before: &serde_yaml::Value,
    after: &serde_yaml::Value,
    action: &str,
    profile_name: &str,
) -> Result<(), AppError> {
    for key in DANGEROUS_AGENT_INBOUND_CONTROL_KEYS {
        let yaml_key = serde_yaml::Value::String(key.into());
        let before_val = before.as_mapping().and_then(|map| map.get(&yaml_key));
        let after_val = after.as_mapping().and_then(|map| map.get(&yaml_key));
        if after_val.is_some_and(|val| !val.is_null()) && after_val != before_val {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{action} is not permitted to introduce or modify dangerous inbound/control setting '{key}' on profile '{profile_name}'"
                ),
            ));
        }
    }
    Ok(())
}

/// Produce a typed, redacted `PipelineConfig` suitable for MCP read/preview responses.
///
/// - For `op: raw-yaml`: parses the YAML (stripping 100% of `# comments` so
///   credentials written inside comments can never leak), runs `redact_yaml_value`,
///   and emits the clean, comment-stripped, redacted YAML semantic view.
/// - For `op: js`: replaces inline `code` with a safe redacted size/line summary
///   without echoing raw source or credential literals.
/// - For `op: upsert-group`: redacts health-check `url` if it contains credentials,
///   query parameters, or sensitive fragments.
pub fn redact_pipeline_config_for_mcp(config: &PipelineConfig) -> PipelineConfig {
    let steps = config.steps.iter().map(redact_step_for_mcp).collect();
    PipelineConfig {
        version: config.version,
        steps,
    }
}

/// Produce a comment-stripped, credential-redacted JSON projection of `config`
/// for MCP read and preview responses.
pub fn redact_pipeline_for_mcp(config: &PipelineConfig) -> serde_json::Value {
    let redacted = redact_pipeline_config_for_mcp(config);
    serde_json::to_value(redacted)
        .unwrap_or_else(|_| serde_json::json!({ "version": config.version, "steps": [] }))
}

/// Restore `[REDACTED]` / `[REDACTED_URL]` placeholders in an Agent-submitted
/// `PipelineConfig` from matching steps in `current`, fail-closed on any
/// unresolved placeholder, and then enforce `validate_agent_pipeline_update`.
///
/// `raw-yaml` steps that contain no placeholders are left verbatim so user
/// comments and formatting are never disturbed.
pub fn restore_pipeline_placeholders(
    current: &PipelineConfig,
    next: &mut PipelineConfig,
) -> Result<(), AppError> {
    for step in &mut next.steps {
        let orig_step = current.steps.iter().find(|existing| existing.id == step.id);
        match &mut step.op {
            PipelineOp::RawYaml(raw_op) => {
                if let Some(PipelineStep {
                    op: PipelineOp::RawYaml(orig_raw),
                    ..
                }) = orig_step
                    && raw_op.yaml == orig_raw.yaml
                {
                    continue;
                }
                if let Some(cand_map) = parse_raw_yaml_mapping(&raw_op.yaml)? {
                    let mut candidate = serde_yaml::Value::Mapping(cand_map);
                    if !is_redacted_placeholder_str(&raw_op.yaml)
                        && ensure_no_redacted_placeholders(&candidate, &step.id, "pipeline raw-yaml")
                            .is_ok()
                    {
                        continue;
                    }
                    if let Some(PipelineStep {
                        op: PipelineOp::RawYaml(orig_raw),
                        ..
                    }) = orig_step
                        && let Some(orig_map) = parse_raw_yaml_mapping(&orig_raw.yaml)?
                    {
                        let original = serde_yaml::Value::Mapping(orig_map);
                        restore_redacted_yaml_value(&original, &mut candidate)?;
                    }
                    ensure_no_redacted_placeholders(&candidate, &step.id, "pipeline raw-yaml")?;
                    raw_op.yaml = serde_yaml::to_string(&candidate).map_err(|error| {
                        AppError::new(
                            ErrorCode::StorageFailed,
                            format!("failed to serialize restored raw-yaml: {error}"),
                        )
                    })?;
                } else if is_redacted_placeholder_str(&raw_op.yaml) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "raw-yaml step '{}' contains an unresolved redaction placeholder",
                            step.id
                        ),
                    ));
                }
            }
            PipelineOp::UpsertGroup(group_op)
                if group_op
                    .url
                    .as_deref()
                    .is_some_and(is_redacted_placeholder_str) =>
            {
                if let Some(PipelineStep {
                    op: PipelineOp::UpsertGroup(orig_group),
                    ..
                }) = orig_step
                    && let Some(orig_url) = &orig_group.url
                {
                    group_op.url = Some(orig_url.clone());
                } else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "upsert-group step '{}' contains unresolved redaction placeholder in 'url'",
                            step.id
                        ),
                    ));
                }
            }
            PipelineOp::ProxyNode(node_op) => match &mut node_op.target {
                ProxyNodeTarget::Inline(cand_map) => {
                    let mut cand_val = serde_yaml::Value::Mapping(cand_map.clone());
                    if !yaml_value_contains_redacted_placeholder(&cand_val) {
                        continue;
                    }
                    let Some(PipelineStep {
                        op:
                            PipelineOp::ProxyNode(ProxyNodeOp {
                                target: ProxyNodeTarget::Inline(orig_map),
                                ..
                            }),
                        ..
                    }) = orig_step
                    else {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "proxy-node step '{}' contains unresolved redaction placeholder in 'target.inline'",
                                step.id
                            ),
                        ));
                    };
                    let orig_val = serde_yaml::Value::Mapping(orig_map.clone());
                    validate_proxy_placeholder_restore_binding(
                        &orig_val,
                        &cand_val,
                        &format!("proxy-node step '{}'", step.id),
                    )?;
                    restore_redacted_yaml_value(&orig_val, &mut cand_val)?;
                    ensure_no_redacted_placeholders(
                        &cand_val,
                        &format!("{}.target.inline", step.id),
                        "pipeline raw-yaml",
                    )?;
                    if let serde_yaml::Value::Mapping(restored_map) = cand_val {
                        *cand_map = restored_map;
                    }
                }
                ProxyNodeTarget::Uri(cand_uri) => {
                    if !is_redacted_placeholder_str(cand_uri) {
                        continue;
                    }
                    let Some(PipelineStep {
                        op:
                            PipelineOp::ProxyNode(ProxyNodeOp {
                                target: ProxyNodeTarget::Uri(orig_uri),
                                ..
                            }),
                        ..
                    }) = orig_step
                    else {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "proxy-node step '{}' contains unresolved redaction placeholder in 'target.uri'",
                                step.id
                            ),
                        ));
                    };
                    restore_proxy_uri_placeholder(&step.id, orig_uri, cand_uri)?;
                }
                ProxyNodeTarget::NodeId(_) | ProxyNodeTarget::Proxy(_) => {}
            },
            PipelineOp::ChainProvider(chain_op)
                if chain_op
                    .override_expr
                    .as_deref()
                    .is_some_and(is_redacted_placeholder_str) =>
            {
                if chain_op.override_expr.as_deref() == Some("[REDACTED]")
                    && let Some(PipelineStep {
                        op: PipelineOp::ChainProvider(orig_chain),
                        ..
                    }) = orig_step
                    && orig_chain.provider == chain_op.provider
                    && let Some(orig_expr) = &orig_chain.override_expr
                {
                    chain_op.override_expr = Some(orig_expr.clone());
                } else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "chain-provider step '{}' contains unresolved redaction placeholder in 'override-expr' or changed target provider",
                            step.id
                        ),
                    ));
                }
            }
            PipelineOp::Js(js_op) => {
                if let Some(cand_code) = &mut js_op.code {
                    let orig_code = match orig_step {
                        Some(PipelineStep {
                            op:
                                PipelineOp::Js(JsOp {
                                    code: Some(existing),
                                    ..
                                }),
                            ..
                        }) => Some(existing),
                        _ => None,
                    };
                    if orig_code.is_some_and(|existing| cand_code == existing) {
                        continue;
                    }
                    if let Some(existing) = orig_code
                        && cand_code.trim() == redact_js_code_placeholder(existing)
                    {
                        *cand_code = existing.clone();
                        continue;
                    }
                    if contains_redacted_js_or_secret_placeholder(cand_code) {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "js step '{}' contains an unresolved redaction placeholder in 'code'; keep the exact redacted placeholder unchanged to preserve existing source, or supply real JavaScript source",
                                step.id
                            ),
                        ));
                    }
                }
                if let Some(cand_file) = &js_op.file
                    && contains_redacted_js_or_secret_placeholder(cand_file)
                {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "js step '{}' contains an unresolved redaction placeholder in 'file'",
                            step.id
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Restore `[REDACTED]` / `[REDACTED_URL]` placeholders in an Agent-submitted
/// `PipelineConfig` from matching steps in `current`, fail-closed on any
/// unresolved placeholder, and then enforce `validate_agent_pipeline_update`.
pub fn restore_and_validate_pipeline_for_agent(
    current: &PipelineConfig,
    next: &mut PipelineConfig,
) -> Result<(), AppError> {
    restore_pipeline_placeholders(current, next)?;
    validate_agent_pipeline_update(current, next)
}

fn redact_step_for_mcp(step: &PipelineStep) -> PipelineStep {
    let op = match &step.op {
        PipelineOp::ProxyNode(node_op) => {
            PipelineOp::ProxyNode(redact_proxy_node_op_for_mcp(node_op))
        }
        PipelineOp::ChainProvider(chain_op) => PipelineOp::ChainProvider(ChainProviderOp {
            override_expr: chain_op
                .override_expr
                .as_ref()
                .map(|_| "[REDACTED]".to_owned()),
            ..chain_op.clone()
        }),
        PipelineOp::UpsertGroup(group_op) => PipelineOp::UpsertGroup(UpsertGroupOp {
            url: group_op.url.as_deref().map(redact_healthcheck_url),
            ..group_op.clone()
        }),
        PipelineOp::RawYaml(raw_op) => PipelineOp::RawYaml(RawYamlOp {
            yaml: redact_raw_yaml_strip_comments(&raw_op.yaml),
        }),
        PipelineOp::Js(js_op) => PipelineOp::Js(redact_js_op_for_mcp(js_op)),
        other => other.clone(),
    };
    PipelineStep {
        id: step.id.clone(),
        name: step.name.clone(),
        enabled: step.enabled,
        on_missing: step.on_missing,
        op,
    }
}

fn redact_raw_yaml_strip_comments(raw: &str) -> String {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return String::new();
    }
    let Ok(parsed) = serde_yaml::from_str::<serde_yaml::Value>(cleaned) else {
        // Fail-closed: never echo unparseable raw text that may contain comments or secrets.
        return "[REDACTED: invalid raw-yaml]".to_owned();
    };
    if parsed.is_null() {
        return String::new();
    }
    let redacted = redact_yaml_value(&parsed);
    serde_yaml::to_string(&redacted).unwrap_or_else(|_| "[REDACTED: raw-yaml]".to_owned())
}

fn redact_js_code_placeholder(source: &str) -> String {
    let lines = source.lines().count();
    format!("[REDACTED JS: {lines} lines, {} bytes]", source.len())
}

fn redact_js_op_for_mcp(op: &JsOp) -> JsOp {
    let code = op
        .code
        .as_ref()
        .map(|source| redact_js_code_placeholder(source));
    JsOp {
        code,
        file: op.file.clone(),
    }
}

fn redact_healthcheck_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return "[REDACTED_URL]".to_owned();
    };
    let has_userinfo = !parsed.username().is_empty() || parsed.password().is_some();
    let has_query = parsed.query().is_some();
    let sensitive_fragment = parsed.fragment().is_some_and(|frag| {
        let lower = frag.to_ascii_lowercase();
        lower.contains("token")
            || lower.contains("secret")
            || lower.contains("key")
            || lower.contains("pass")
            || lower.contains("auth")
    });
    if has_userinfo || has_query || sensitive_fragment {
        "[REDACTED_URL]".to_owned()
    } else {
        trimmed.to_owned()
    }
}

type RestrictedRawYamlMap = BTreeMap<String, (bool, BTreeMap<String, serde_yaml::Value>)>;

fn redact_proxy_node_op_for_mcp(op: &ProxyNodeOp) -> ProxyNodeOp {
    let target = match &op.target {
        ProxyNodeTarget::Inline(map) => {
            let redacted = redact_yaml_value(&serde_yaml::Value::Mapping(map.clone()));
            let redacted_map = match redacted {
                serde_yaml::Value::Mapping(m) => m,
                _ => serde_yaml::Mapping::new(),
            };
            ProxyNodeTarget::Inline(redacted_map)
        }
        ProxyNodeTarget::Uri(raw_uri) => ProxyNodeTarget::Uri(redact_proxy_uri_for_mcp(raw_uri)),
        ProxyNodeTarget::NodeId(id) => ProxyNodeTarget::NodeId(id.clone()),
        ProxyNodeTarget::Proxy(name) => ProxyNodeTarget::Proxy(name.clone()),
    };
    ProxyNodeOp {
        target,
        alias: op.alias.clone(),
        dialer: op.dialer.clone(),
        groups: op.groups.clone(),
        position: op.position,
    }
}

/// Redact credentials and non-allowlisted query parameters inside a proxy URI
/// (`socks5://`, `vless://`, `ss://` SIP002 or legacy full-base64, etc.) while
/// preserving scheme, host, port, safe transport parameters, and non-sensitive
/// display fragments. Fails closed to `"[REDACTED_URL]"` on opaque or unparseable URIs.
pub fn redact_proxy_uri_for_mcp(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(parts) = parse_proxy_uri_parts(trimmed) else {
        return "[REDACTED_URL]".to_owned();
    };

    let mut out = format!("{}://", parts.scheme);
    if parts.had_userinfo {
        out.push_str("[REDACTED]@");
    }
    out.push_str(&parts.host);
    if let Some(port) = parts.explicit_port {
        write!(out, ":{port}").unwrap();
    }
    if !parts.path.is_empty() {
        if parts.path == "/" {
            out.push('/');
        } else {
            out.push_str("/[REDACTED]");
        }
    }
    if let Some(raw_query) = &parts.query {
        let redacted_pairs: Vec<String> = raw_query
            .split('&')
            .map(|pair| {
                if let Some((key, val)) = pair.split_once('=') {
                    let safe_encryption = key.trim().eq_ignore_ascii_case("encryption")
                        && (val.trim().is_empty() || val.trim().eq_ignore_ascii_case("none"));
                    if (safe_encryption || is_safe_proxy_uri_query_key(key))
                        && !val.contains('@')
                        && !is_sensitive_fragment(val)
                    {
                        pair.to_owned()
                    } else {
                        format!("{key}=[REDACTED]")
                    }
                } else {
                    "[REDACTED]".to_owned()
                }
            })
            .collect();
        out.push('?');
        out.push_str(&redacted_pairs.join("&"));
    }
    if let Some(fragment) = &parts.fragment
        && !fragment.is_empty()
    {
        if is_sensitive_fragment(fragment) {
            out.push_str("#[REDACTED]");
        } else {
            out.push('#');
            out.push_str(fragment);
        }
    }
    out
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ParsedProxyUriParts {
    scheme: String,
    had_userinfo: bool,
    host: String,
    explicit_port: Option<u16>,
    effective_port: u16,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProxyUriDestination {
    scheme: String,
    host: String,
    port: u16,
}

fn parse_proxy_uri_parts(raw: &str) -> Option<ParsedProxyUriParts> {
    let trimmed = raw.trim();
    let (scheme_raw, rest) = trimmed.split_once("://")?;
    if scheme_raw.is_empty()
        || !scheme_raw.as_bytes()[0].is_ascii_alphabetic()
        || !scheme_raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let scheme = scheme_raw.to_ascii_lowercase();
    if matches!(scheme.as_str(), "vmess" | "ssr") {
        return None;
    }

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    if authority.is_empty() {
        return None;
    }

    let (had_userinfo, host_port_owned) = if let Some((_userinfo, hp)) = authority.rsplit_once('@')
    {
        (true, hp.to_owned())
    } else if scheme == "ss" {
        let decoded = decode_base64_utf8(authority)?;
        let (_method_pass, hp) = decoded.rsplit_once('@')?;
        (true, hp.to_owned())
    } else {
        (false, authority.to_owned())
    };

    if host_port_owned.is_empty() {
        return None;
    }

    let (tail_no_frag, raw_fragment) = match tail.split_once('#') {
        Some((before, frag)) => (before, Some(frag.to_owned())),
        None => (tail, None),
    };
    let (raw_path, raw_query) = match tail_no_frag.split_once('?') {
        Some((path_part, query_part)) => (path_part.to_owned(), Some(query_part.to_owned())),
        None => (tail_no_frag.to_owned(), None),
    };

    let sanitized_url = format!("{scheme}://{host_port_owned}{raw_path}");
    let parsed = url::Url::parse(&sanitized_url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let effective_port = parsed.port_or_known_default()?;
    let explicit_port = parsed.port();

    Some(ParsedProxyUriParts {
        scheme,
        had_userinfo,
        host,
        explicit_port,
        effective_port,
        path: raw_path,
        query: raw_query,
        fragment: raw_fragment,
    })
}

fn decode_base64_utf8(encoded: &str) -> Option<String> {
    let cleaned = encoded.trim();
    for bytes in [
        STANDARD.decode(cleaned),
        STANDARD_NO_PAD.decode(cleaned),
        URL_SAFE.decode(cleaned),
        URL_SAFE_NO_PAD.decode(cleaned),
    ] {
        if let Ok(decoded) = bytes
            && let Ok(text) = String::from_utf8(decoded)
        {
            return Some(text);
        }
    }
    None
}

fn is_safe_proxy_uri_query_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "type"
            | "security"
            | "flow"
            | "sni"
            | "servername"
            | "fp"
            | "fingerprint"
            | "alpn"
            | "host"
            | "servicename"
            | "mode"
            | "allowinsecure"
            | "insecure"
            | "udp"
            | "obfs"
            | "upmbps"
            | "downmbps"
            | "congestion_control"
            | "udp_relay_mode"
            | "network"
    )
}

fn is_sensitive_fragment(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("key")
        || lower.contains("pass")
        || lower.contains("auth")
}

fn extract_proxy_uri_destination(raw: &str) -> Option<ProxyUriDestination> {
    let parts = parse_proxy_uri_parts(raw)?;
    Some(ProxyUriDestination {
        scheme: parts.scheme,
        host: parts.host,
        port: parts.effective_port,
    })
}

fn strip_uri_fragment(uri: &str) -> &str {
    uri.split_once('#').map_or(uri, |(before, _)| before)
}

fn restore_proxy_uri_placeholder(
    step_id: &str,
    orig_uri: &str,
    cand_uri: &mut String,
) -> Result<(), AppError> {
    let orig_redacted = redact_proxy_uri_for_mcp(orig_uri);
    let orig_dest = extract_proxy_uri_destination(orig_uri);
    let cand_dest = extract_proxy_uri_destination(cand_uri);

    if cand_uri.as_str() == orig_redacted && (orig_dest.is_none() || orig_dest == cand_dest) {
        *cand_uri = orig_uri.to_owned();
        return Ok(());
    }

    if orig_dest.is_some()
        && orig_dest == cand_dest
        && strip_uri_fragment(cand_uri) == strip_uri_fragment(&orig_redacted)
    {
        let cand_fragment = cand_uri.split_once('#').map(|(_, frag)| frag);
        if cand_fragment.is_some_and(is_redacted_placeholder_str) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "proxy-node step '{step_id}' target.uri contains an unresolved redaction placeholder in fragment"
                ),
            ));
        }
        let orig_base = strip_uri_fragment(orig_uri);
        *cand_uri = match cand_fragment {
            Some(frag) if !frag.is_empty() => format!("{orig_base}#{frag}"),
            _ => orig_base.to_owned(),
        };
        return Ok(());
    }

    Err(AppError::new(
        ErrorCode::ValidationFailed,
        format!(
            "proxy-node step '{step_id}' cannot restore redacted credentials because target.uri destination or parameters do not match the existing step"
        ),
    ))
}

fn normalized_proxy_destination(map: &serde_yaml::Mapping) -> Option<(String, String, u64)> {
    let proxy_type = mapping_str_field(map, "type")?.trim().to_ascii_lowercase();
    let server = mapping_str_field(map, "server")?
        .trim()
        .to_ascii_lowercase();
    let port_val = map
        .get(serde_yaml::Value::String("port".into()))
        .map(unwrap_yaml_tagged)?;
    let port = port_val
        .as_u64()
        .or_else(|| port_val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))?;
    if proxy_type.is_empty() || server.is_empty() || !(1..=65535).contains(&port) {
        return None;
    }
    Some((proxy_type, server, port))
}

fn is_safe_top_level_proxy_metadata_key(key: &str) -> bool {
    matches!(
        key,
        "name" | "udp" | "tfo" | "mptcp" | "ip-version" | "client-fingerprint"
    )
}

fn is_endpoint_or_url_key(key: &str) -> bool {
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    compact == "url"
        || compact == "urls"
        || compact.ends_with("url")
        || compact.ends_with("urls")
        || compact.contains("host")
        || compact.contains("server")
        || compact.contains("endpoint")
        || compact.contains("address")
        || compact.contains("addr")
        || compact == "sni"
        || compact == "ip"
        || compact == "ipv6"
        || compact == "port"
        || compact == "ports"
        || compact == "mport"
        || compact == "path"
        || compact == "headers"
        || compact == "header"
        || compact.ends_with("headers")
}

fn validate_nested_proxy_binding(
    key_name: &str,
    path: &str,
    orig_val: &serde_yaml::Value,
    redacted_val: &serde_yaml::Value,
    cand_val: &serde_yaml::Value,
    context: &str,
) -> Result<(), AppError> {
    let orig_u = unwrap_yaml_tagged(orig_val);
    let redacted_u = unwrap_yaml_tagged(redacted_val);
    let cand_u = unwrap_yaml_tagged(cand_val);

    if cand_u == orig_u || cand_u == redacted_u {
        return Ok(());
    }
    if is_redacted_placeholder_value(redacted_u) {
        if is_redacted_placeholder_value(cand_u) {
            return Ok(());
        }
        if !yaml_value_contains_redacted_placeholder(cand_u) && !is_endpoint_or_url_key(key_name) {
            return Ok(());
        }
    }

    match (orig_u, redacted_u, cand_u) {
        (
            serde_yaml::Value::Mapping(orig_map),
            serde_yaml::Value::Mapping(redacted_map),
            serde_yaml::Value::Mapping(cand_map),
        ) => {
            if orig_map.len() != cand_map.len() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} cannot restore redacted credentials because nested connection mapping '{path}' added or removed fields"
                    ),
                ));
            }
            for (child_key, orig_child) in orig_map {
                let child_key_str = yaml_key_as_str(child_key).unwrap_or("<key>");
                let child_path = format!("{path}.{child_key_str}");
                let Some(cand_child) = cand_map.get(child_key) else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "{context} cannot restore redacted credentials because nested connection field '{child_path}' was removed"
                        ),
                    ));
                };
                let redacted_child = redacted_map.get(child_key).unwrap_or(orig_child);
                validate_nested_proxy_binding(
                    child_key_str,
                    &child_path,
                    orig_child,
                    redacted_child,
                    cand_child,
                    context,
                )?;
            }
            Ok(())
        }
        (
            serde_yaml::Value::Sequence(orig_seq),
            serde_yaml::Value::Sequence(redacted_seq),
            serde_yaml::Value::Sequence(cand_seq),
        ) => {
            if orig_seq.len() != cand_seq.len() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} cannot restore redacted credentials because nested connection list '{path}' changed length"
                    ),
                ));
            }
            for (idx, (orig_item, cand_item)) in orig_seq.iter().zip(cand_seq.iter()).enumerate() {
                let redacted_item = redacted_seq.get(idx).unwrap_or(orig_item);
                let item_path = format!("{path}[{idx}]");
                validate_nested_proxy_binding(
                    key_name,
                    &item_path,
                    orig_item,
                    redacted_item,
                    cand_item,
                    context,
                )?;
            }
            Ok(())
        }
        _ => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "{context} cannot restore redacted credentials because endpoint/connection field '{path}' changed"
            ),
        )),
    }
}

/// Fail-closed verification that a proxy mapping carrying `[REDACTED]` /
/// `[REDACTED_URL]` placeholders has NOT altered its destination `(type, server, port)`
/// or any non-redacted endpoint/connection/transport field (including nested
/// `realm-opts`, `ws-opts`, `grpc-opts`, `h2-opts`, `http-opts`, `sni`, `servername`,
/// etc.). Only safe top-level metadata (`name`, `udp`, `tfo`, `mptcp`, `ip-version`,
/// `client-fingerprint`) or explicit non-URL credential replacement may differ.
pub(crate) fn validate_proxy_placeholder_restore_binding(
    original: &serde_yaml::Value,
    candidate: &serde_yaml::Value,
    context: &str,
) -> Result<(), AppError> {
    let Some(orig_map) = unwrap_yaml_tagged(original).as_mapping() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("{context} cannot restore redacted credentials from non-mapping proxy"),
        ));
    };
    let Some(cand_map) = unwrap_yaml_tagged(candidate).as_mapping() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("{context} cannot restore redacted credentials into non-mapping proxy"),
        ));
    };
    let orig_dest = normalized_proxy_destination(orig_map);
    let cand_dest = normalized_proxy_destination(cand_map);
    if orig_dest.is_none() || orig_dest != cand_dest {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "{context} cannot restore redacted credentials because proxy destination (type, server, port) changed or is invalid"
            ),
        ));
    }

    let redacted_orig = redact_yaml_value(original);
    let redacted_map = redacted_orig.as_mapping();

    for (key, cand_val) in cand_map {
        let Some(key_str) = yaml_key_as_str(key) else {
            if orig_map.get(key) != Some(cand_val) {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} cannot restore redacted credentials because non-string proxy key changed"
                    ),
                ));
            }
            continue;
        };
        if matches!(key_str, "type" | "server" | "port") {
            continue;
        }
        if is_safe_top_level_proxy_metadata_key(key_str) {
            if yaml_value_contains_redacted_placeholder(cand_val) {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} contains unresolved redaction placeholder in metadata field '{key_str}'"
                    ),
                ));
            }
            continue;
        }
        let Some(orig_val) = orig_map.get(key) else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "{context} cannot restore redacted credentials because new connection field '{key_str}' was added while keeping redacted placeholders"
                ),
            ));
        };
        let redacted_val = redacted_map.and_then(|m| m.get(key)).unwrap_or(orig_val);
        validate_nested_proxy_binding(key_str, key_str, orig_val, redacted_val, cand_val, context)?;
    }

    for key in orig_map.keys() {
        let Some(key_str) = yaml_key_as_str(key) else {
            if !cand_map.contains_key(key) {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} cannot restore redacted credentials because a proxy key was removed"
                    ),
                ));
            }
            continue;
        };
        if matches!(key_str, "type" | "server" | "port")
            || is_safe_top_level_proxy_metadata_key(key_str)
        {
            continue;
        }
        if !cand_map.contains_key(key) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "{context} cannot restore redacted credentials because connection field '{key_str}' was removed while keeping redacted placeholders"
                ),
            ));
        }
    }

    Ok(())
}

fn yaml_value_contains_redacted_placeholder(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(text) => is_redacted_placeholder_str(text),
        serde_yaml::Value::Mapping(map) => map.iter().any(|(k, v)| {
            yaml_value_contains_redacted_placeholder(k)
                || yaml_value_contains_redacted_placeholder(v)
        }),
        serde_yaml::Value::Sequence(items) => {
            items.iter().any(yaml_value_contains_redacted_placeholder)
        }
        serde_yaml::Value::Tagged(tagged) => {
            yaml_value_contains_redacted_placeholder(&tagged.value)
        }
        _ => false,
    }
}

fn is_restricted_inline_proxy_key(key: &str, value: &serde_yaml::Value) -> bool {
    if RESERVED_PIPELINE_KEYS.contains(&key) || DANGEROUS_AGENT_INBOUND_CONTROL_KEYS.contains(&key)
    {
        return true;
    }
    if PROTECTED_AGENT_NETWORK_KEYS.contains(&key) {
        if key == "port" {
            return false;
        }
        if key == "tls" {
            return !value.is_bool();
        }
        return true;
    }
    false
}

fn collect_restricted_inline_proxy_entries(config: &PipelineConfig) -> RestrictedRawYamlMap {
    let mut restricted_by_step = BTreeMap::new();
    for step in &config.steps {
        let PipelineOp::ProxyNode(ProxyNodeOp {
            target: ProxyNodeTarget::Inline(map),
            ..
        }) = &step.op
        else {
            continue;
        };
        let mut restricted_keys = BTreeMap::new();
        for (raw_key, val) in map {
            let Some(key) = raw_key.as_str() else {
                continue;
            };
            if is_restricted_inline_proxy_key(key, val) {
                restricted_keys.insert(key.to_owned(), val.clone());
            }
        }
        if !restricted_keys.is_empty() {
            restricted_by_step.insert(step.id.clone(), (step.enabled, restricted_keys));
        }
    }
    restricted_by_step
}

fn collect_protected_step_positions<'a>(
    config: &'a PipelineConfig,
    restricted_raw: &RestrictedRawYamlMap,
    restricted_inline: &RestrictedRawYamlMap,
) -> Vec<(usize, &'a str)> {
    config
        .steps
        .iter()
        .enumerate()
        .filter_map(|(idx, step)| {
            let is_protected =
                restricted_raw.contains_key(&step.id) || restricted_inline.contains_key(&step.id);
            is_protected.then_some((idx, step.id.as_str()))
        })
        .collect()
}

fn collect_restricted_raw_yaml_entries(
    config: &PipelineConfig,
) -> Result<RestrictedRawYamlMap, AppError> {
    let mut restricted_by_step = BTreeMap::new();
    for step in &config.steps {
        let PipelineOp::RawYaml(raw_op) = &step.op else {
            continue;
        };
        let Some(mapping) = parse_raw_yaml_mapping(&raw_op.yaml)? else {
            continue;
        };
        let mut restricted_keys = BTreeMap::new();
        for (raw_key, val) in mapping {
            let Some(key) = raw_key.as_str() else {
                continue;
            };
            let target = raw_yaml_effective_target_key(key);
            if !AGENT_ALLOWED_PIPELINE_KEYS.contains(&target) {
                restricted_keys.insert(key.to_owned(), val);
            }
        }
        if !restricted_keys.is_empty() {
            restricted_by_step.insert(step.id.clone(), (step.enabled, restricted_keys));
        }
    }
    Ok(restricted_by_step)
}

fn first_differing_restricted_key(
    current: &RestrictedRawYamlMap,
    next: &RestrictedRawYamlMap,
) -> Option<String> {
    for (step_id, (next_enabled, next_keys)) in next {
        match current.get(step_id) {
            None => return next_keys.keys().next().cloned(),
            Some((cur_enabled, cur_keys)) => {
                if cur_enabled != next_enabled {
                    return next_keys.keys().next().cloned();
                }
                for (key, next_val) in next_keys {
                    if cur_keys.get(key) != Some(next_val) {
                        return Some(key.clone());
                    }
                }
                for key in cur_keys.keys() {
                    if !next_keys.contains_key(key) {
                        return Some(key.clone());
                    }
                }
            }
        }
    }
    for (step_id, (_, cur_keys)) in current {
        if !next.contains_key(step_id) {
            return cur_keys.keys().next().cloned();
        }
    }
    None
}

fn is_redacted_placeholder_str(text: &str) -> bool {
    text.contains("[REDACTED]")
        || text.contains("[REDACTED_URL]")
        || text.contains("[REDACTED_SECRET]")
        || text.contains("[REDACTED TAILSCALE CREDENTIAL]")
}

fn contains_redacted_js_or_secret_placeholder(text: &str) -> bool {
    is_redacted_placeholder_str(text) || text.contains("[REDACTED JS:")
}

pub(crate) fn is_redacted_placeholder_value(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(text) => matches!(
            text.as_str(),
            "[REDACTED]"
                | "[REDACTED_URL]"
                | "[REDACTED_SECRET]"
                | "[REDACTED TAILSCALE CREDENTIAL]"
        ),
        serde_yaml::Value::Tagged(tagged) => is_redacted_placeholder_value(&tagged.value),
        _ => false,
    }
}

fn mapping_str_field<'a>(map: &'a serde_yaml::Mapping, key: &str) -> Option<&'a str> {
    map.get(serde_yaml::Value::String(key.into()))
        .and_then(yaml_key_as_str)
}

fn mapping_port(map: &serde_yaml::Mapping) -> Option<u64> {
    let val = map
        .get(serde_yaml::Value::String("port".into()))
        .map(unwrap_yaml_tagged)?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum SeqItemKey {
    /// Proxy-like entry bound to destination `(name, type, server, port)` so
    /// credential restoration can never be redirected to a different host/port/type.
    ProxyIdentity {
        name: String,
        proxy_type: String,
        server: String,
        port: u64,
    },
    /// Unnamed endpoint entry keyed by `(type?, server, port)`.
    ServerPort {
        proxy_type: Option<String>,
        server: String,
        port: u64,
    },
    /// Non-proxy named sequence item (e.g. `proxy-groups` without `server`/`port`).
    Named { name: String, kind: Option<String> },
}

fn mapping_seq_item_key(map: &serde_yaml::Mapping) -> Option<SeqItemKey> {
    let has_server = map.contains_key(serde_yaml::Value::String("server".into()));
    let has_port = map.contains_key(serde_yaml::Value::String("port".into()));
    let name = mapping_str_field(map, "name").map(str::to_owned);
    let kind = mapping_str_field(map, "type").map(str::to_owned);
    if has_server || has_port {
        let server = mapping_str_field(map, "server")?.to_owned();
        let port = mapping_port(map)?;
        if let Some(name) = name {
            let proxy_type = kind?;
            Some(SeqItemKey::ProxyIdentity {
                name,
                proxy_type,
                server,
                port,
            })
        } else {
            Some(SeqItemKey::ServerPort {
                proxy_type: kind,
                server,
                port,
            })
        }
    } else {
        name.map(|name| SeqItemKey::Named { name, kind })
    }
}

pub(crate) fn restore_redacted_yaml_value(
    original: &serde_yaml::Value,
    candidate: &mut serde_yaml::Value,
) -> Result<usize, AppError> {
    if is_redacted_placeholder_value(candidate) {
        *candidate = original.clone();
        return Ok(1);
    }
    let original_unwrapped = unwrap_yaml_tagged(original);
    match (original_unwrapped, candidate) {
        (_, serde_yaml::Value::Tagged(tagged)) => {
            restore_redacted_yaml_value(original_unwrapped, &mut tagged.value)
        }
        (serde_yaml::Value::Mapping(orig_map), serde_yaml::Value::Mapping(cand_map)) => {
            let mut restored = 0;
            for (key, cand_val) in cand_map.iter_mut() {
                let Some(orig_val) = orig_map.get(key) else {
                    continue;
                };
                if is_redacted_placeholder_value(cand_val) {
                    *cand_val = orig_val.clone();
                    restored += 1;
                } else {
                    restored += restore_redacted_yaml_value(orig_val, cand_val)?;
                }
            }
            Ok(restored)
        }
        (serde_yaml::Value::Sequence(orig_seq), serde_yaml::Value::Sequence(cand_seq)) => {
            // `None` marks an ambiguous duplicate identity in `orig_seq`, which must fail closed.
            let mut orig_by_key: BTreeMap<SeqItemKey, Option<&serde_yaml::Value>> = BTreeMap::new();
            for item in orig_seq {
                if let Some(map) = unwrap_yaml_tagged(item).as_mapping()
                    && let Some(key) = mapping_seq_item_key(map)
                {
                    orig_by_key
                        .entry(key)
                        .and_modify(|slot| *slot = None)
                        .or_insert(Some(item));
                }
            }
            let mut cand_counts: BTreeMap<SeqItemKey, usize> = BTreeMap::new();
            for item in cand_seq.iter() {
                if let Some(map) = unwrap_yaml_tagged(item).as_mapping()
                    && let Some(key) = mapping_seq_item_key(map)
                {
                    *cand_counts.entry(key).or_insert(0) += 1;
                }
            }
            let mut restored = 0;
            for cand_item in cand_seq.iter_mut() {
                let seq_key = unwrap_yaml_tagged(cand_item)
                    .as_mapping()
                    .and_then(mapping_seq_item_key);
                let matched_orig = seq_key
                    .as_ref()
                    .filter(|key| cand_counts.get(*key).copied().unwrap_or(0) == 1)
                    .and_then(|key| orig_by_key.get(key).copied().flatten());
                if let Some(orig_item) = matched_orig {
                    if yaml_value_contains_redacted_placeholder(cand_item)
                        && seq_key.as_ref().is_some_and(|key| {
                            matches!(
                                key,
                                SeqItemKey::ProxyIdentity { .. } | SeqItemKey::ServerPort { .. }
                            )
                        })
                    {
                        validate_proxy_placeholder_restore_binding(
                            orig_item,
                            cand_item,
                            "raw-yaml proxy entry",
                        )?;
                    }
                    restored += restore_redacted_yaml_value(orig_item, cand_item)?;
                }
            }
            Ok(restored)
        }
        _ => Ok(0),
    }
}

pub(crate) fn ensure_no_redacted_placeholders(
    value: &serde_yaml::Value,
    path: &str,
    context: &str,
) -> Result<(), AppError> {
    match value {
        serde_yaml::Value::String(text) => {
            if is_redacted_placeholder_str(text) {
                let loc = if path.is_empty() { "<root>" } else { path };
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{context} contains unresolved redaction placeholder at '{loc}'; keep existing node/provider names unchanged to auto-preserve credentials, or supply real credentials for new or renamed entries"
                    ),
                ));
            }
            Ok(())
        }
        serde_yaml::Value::Mapping(map) => {
            for (key, val) in map {
                let key_display = yaml_key_as_str(key).unwrap_or("<key>");
                let next_path = if path.is_empty() {
                    key_display.to_owned()
                } else {
                    format!("{path}.{key_display}")
                };
                ensure_no_redacted_placeholders(key, &next_path, context)?;
                ensure_no_redacted_placeholders(val, &next_path, context)?;
            }
            Ok(())
        }
        serde_yaml::Value::Sequence(items) => {
            for (index, item) in items.iter().enumerate() {
                let label = unwrap_yaml_tagged(item)
                    .as_mapping()
                    .and_then(|map| mapping_str_field(map, "name"))
                    .map(|name| format!("{path}[{name}]"))
                    .unwrap_or_else(|| format!("{path}[{index}]"));
                ensure_no_redacted_placeholders(item, &label, context)?;
            }
            Ok(())
        }
        serde_yaml::Value::Tagged(tagged) => {
            ensure_no_redacted_placeholders(&tagged.value, path, context)
        }
        _ => Ok(()),
    }
}
