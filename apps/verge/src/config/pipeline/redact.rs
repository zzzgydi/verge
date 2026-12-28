//! Security guards, allowlists, placeholder restoration, and comment-stripped
//! redacted MCP projections for `pipeline.yaml` v1.

use std::collections::{BTreeMap, HashMap};

use super::{
    JsOp, PipelineConfig, PipelineOp, PipelineStep, RawYamlOp, UpsertGroupOp,
    parse_raw_yaml_mapping,
};
use crate::{
    config::redact_yaml_value,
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
/// 1. `next` must pass full schema and reserved-key validation.
/// 2. Untrusted Agents cannot add, modify, toggle, or remove `op: js` steps
///    (existing user-authored `op: js` steps must remain unchanged).
/// 3. In `op: raw-yaml` steps, Agents may only add, modify, toggle, or remove
///    keys whose effective target is in `AGENT_ALLOWED_PIPELINE_KEYS` (12 keys;
///    `global-client-fingerprint`, network/DNS/TUN/listener/controller keys are rejected).
///    Existing untouched user-authored restricted keys in `current` are preserved.
pub fn validate_agent_pipeline_update(
    current: &PipelineConfig,
    next: &PipelineConfig,
) -> Result<(), AppError> {
    next.validate()?;

    let current_js: Vec<&PipelineStep> = current
        .steps
        .iter()
        .filter(|step| matches!(step.op, PipelineOp::Js(_)))
        .collect();
    let next_js: Vec<&PipelineStep> = next
        .steps
        .iter()
        .filter(|step| matches!(step.op, PipelineOp::Js(_)))
        .collect();
    if current_js != next_js {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            "agent pipeline writes are not permitted to add, modify, toggle, or remove 'js' steps",
        ));
    }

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

    // Preserve exact step index and relative step ordering around every protected
    // step (`op: js` or `op: raw-yaml` touching non-allowlisted keys) so an Agent
    // cannot alter restricted-step execution semantics by reordering steps.
    let current_protected = collect_protected_step_positions(current, &current_restricted);
    let next_protected = collect_protected_step_positions(next, &next_restricted);
    if current_protected != next_protected {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            "agent pipeline writes are not permitted to reorder or shift restricted raw-yaml or 'js' steps",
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
                if !is_redacted_placeholder_str(&raw_op.yaml) {
                    continue;
                }
                let Some(cand_map) = parse_raw_yaml_mapping(&raw_op.yaml)? else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "raw-yaml step '{}' contains an unresolved redaction placeholder",
                            step.id
                        ),
                    ));
                };
                let mut candidate = serde_yaml::Value::Mapping(cand_map);
                if let Some(PipelineStep {
                    op: PipelineOp::RawYaml(orig_raw),
                    ..
                }) = orig_step
                    && let Some(orig_map) = parse_raw_yaml_mapping(&orig_raw.yaml)?
                {
                    let original = serde_yaml::Value::Mapping(orig_map);
                    restore_redacted_yaml_value(&original, &mut candidate);
                }
                ensure_no_redacted_placeholders(&candidate, &step.id)?;
                raw_op.yaml = serde_yaml::to_string(&candidate).map_err(|error| {
                    AppError::new(
                        ErrorCode::StorageFailed,
                        format!("failed to serialize restored raw-yaml: {error}"),
                    )
                })?;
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

fn redact_js_op_for_mcp(op: &JsOp) -> JsOp {
    let code = op.code.as_ref().map(|source| {
        let lines = source.lines().count();
        format!("[REDACTED JS: {lines} lines, {} bytes]", source.len())
    });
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

fn collect_protected_step_positions<'a>(
    config: &'a PipelineConfig,
    restricted: &RestrictedRawYamlMap,
) -> Vec<(usize, &'a str)> {
    config
        .steps
        .iter()
        .enumerate()
        .filter_map(|(idx, step)| {
            let is_protected =
                matches!(step.op, PipelineOp::Js(_)) || restricted.contains_key(&step.id);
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

fn is_redacted_placeholder_value(value: &serde_yaml::Value) -> bool {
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

fn unwrap_yaml_tagged(value: &serde_yaml::Value) -> &serde_yaml::Value {
    match value {
        serde_yaml::Value::Tagged(tagged) => unwrap_yaml_tagged(&tagged.value),
        other => other,
    }
}

fn yaml_key_as_str(key: &serde_yaml::Value) -> Option<&str> {
    match key {
        serde_yaml::Value::String(text) => Some(text.as_str()),
        serde_yaml::Value::Tagged(tagged) => yaml_key_as_str(&tagged.value),
        _ => None,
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

fn restore_redacted_yaml_value(
    original: &serde_yaml::Value,
    candidate: &mut serde_yaml::Value,
) -> usize {
    if is_redacted_placeholder_value(candidate) {
        *candidate = original.clone();
        return 1;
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
                    restored += restore_redacted_yaml_value(orig_val, cand_val);
                }
            }
            restored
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
                let matched_orig = unwrap_yaml_tagged(cand_item)
                    .as_mapping()
                    .and_then(mapping_seq_item_key)
                    .filter(|key| cand_counts.get(key).copied().unwrap_or(0) == 1)
                    .and_then(|key| orig_by_key.get(&key).copied().flatten());
                if let Some(orig_item) = matched_orig {
                    restored += restore_redacted_yaml_value(orig_item, cand_item);
                }
            }
            restored
        }
        _ => 0,
    }
}

fn ensure_no_redacted_placeholders(value: &serde_yaml::Value, path: &str) -> Result<(), AppError> {
    match value {
        serde_yaml::Value::String(text) => {
            if is_redacted_placeholder_str(text) {
                let loc = if path.is_empty() { "<root>" } else { path };
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "pipeline raw-yaml contains unresolved redaction placeholder at '{loc}'; keep existing node/provider names unchanged to auto-preserve credentials, or supply real credentials for new or renamed entries"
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
                ensure_no_redacted_placeholders(key, &next_path)?;
                ensure_no_redacted_placeholders(val, &next_path)?;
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
                ensure_no_redacted_placeholders(item, &label)?;
            }
            Ok(())
        }
        serde_yaml::Value::Tagged(tagged) => ensure_no_redacted_placeholders(&tagged.value, path),
        _ => Ok(()),
    }
}
