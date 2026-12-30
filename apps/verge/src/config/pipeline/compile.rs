//! Deterministic compilation of `PipelineConfig` onto a Clash/Mihomo YAML mapping.
//!
//! Uses the linear-time `regex` crate with bounded pattern length, compiled
//! automaton size, and nesting depth limits for RE2/Mihomo-compatible matching
//! without catastrophic backtracking risk.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::Read,
    path::Path,
};

use serde::{Deserialize, Serialize};

use super::{
    ChainProviderOp, FilterGroupOp, JsOp, OnMissing, PIPELINE_JS_CODE_LIMIT, PipelineConfig,
    PipelineOp, PipelineStep, ProxyGroupType, ProxyNodeOp, ProxyNodeTarget, RESERVED_PIPELINE_KEYS,
    RawYamlOp, RemoveRulesOp, RulePosition, UpsertGroupOp, is_reserved_proxy_name,
    parse_raw_yaml_mapping, validate_clash_rule_entry, validate_safe_relative_js_path,
};
use crate::domain::{AppError, ErrorCode};

const MAX_REGEX_PATTERN_LEN: usize = 512;
const MAX_REGEX_SIZE_LIMIT: usize = 256 * 1024;
const MAX_REGEX_DFA_SIZE_LIMIT: usize = 256 * 1024;
const MAX_REGEX_NEST_LIMIT: u32 = 32;

/// Non-fatal diagnostic emitted when a step with `on-missing: warn` skips a missing target.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PipelineWarning {
    pub step_id: String,
    pub message: String,
}

/// Output of applying a `PipelineConfig` onto a Clash/Mihomo YAML document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PipelineCompileOutput {
    pub value: serde_yaml::Value,
    pub warnings: Vec<PipelineWarning>,
}

/// Resolved manual or URI-parsed proxy node supplied to pipeline compilation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedPipelineNode {
    /// Human-readable default name (e.g., `display_name`, URI fragment, or `PROTO · server:port`).
    pub effective_name: String,
    /// Normalized Mihomo proxy mapping (`type`, `server`, `port`, credentials, etc.).
    pub proxy: serde_yaml::Mapping,
}

pub type NodeResolverFn<'a> = dyn Fn(&str) -> Result<ResolvedPipelineNode, AppError> + 'a;
pub type UriParserFn<'a> = dyn Fn(&str) -> Result<ResolvedPipelineNode, AppError> + 'a;
pub type JsRunnerFn<'a> =
    dyn FnMut(&str, serde_yaml::Value, &str) -> Result<serde_yaml::Value, AppError> + 'a;

/// Shared cross-stage registry mapping manual `node_id` -> runtime proxy name
/// across `global-pipeline.yaml` -> `<profile_id>/pipeline.yaml` compilation so
/// referencing the same `node-id` in both stages updates one single runtime proxy
/// while keeping `inline`/`uri` step-id scoping local to each pipeline file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ManagedProxyRegistry {
    pub node_ids: BTreeMap<String, String>,
}

/// External resolvers and sandbox hooks supplied to [`apply_pipeline_with_context`].
pub struct PipelineCompileContext<'a> {
    pub scripts_root: Option<&'a Path>,
    pub node_resolver: Option<&'a NodeResolverFn<'a>>,
    pub uri_parser: Option<&'a UriParserFn<'a>>,
    pub managed_registry: Option<&'a mut ManagedProxyRegistry>,
    pub js_runner: &'a mut JsRunnerFn<'a>,
}

impl<'a> PipelineCompileContext<'a> {
    pub fn new(js_runner: &'a mut JsRunnerFn<'a>) -> Self {
        Self {
            scripts_root: None,
            node_resolver: None,
            uri_parser: None,
            managed_registry: None,
            js_runner,
        }
    }

    pub fn with_scripts_root(mut self, scripts_root: Option<&'a Path>) -> Self {
        self.scripts_root = scripts_root;
        self
    }

    pub fn with_node_resolver(mut self, node_resolver: &'a NodeResolverFn<'a>) -> Self {
        self.node_resolver = Some(node_resolver);
        self
    }

    pub fn with_uri_parser(mut self, uri_parser: &'a UriParserFn<'a>) -> Self {
        self.uri_parser = Some(uri_parser);
        self
    }

    pub fn with_managed_registry(mut self, registry: &'a mut ManagedProxyRegistry) -> Self {
        self.managed_registry = Some(registry);
        self
    }
}

/// Apply all enabled steps of `pipeline` onto `source` using the injected JS runner.
///
/// The `js_runner` callback receives `(js_source_code, current_yaml_value, step_id)`
/// and must return the transformed YAML mapping. `proxy-node` steps targeting
/// `node-id` or `uri` require [`apply_pipeline_with_context`] with resolvers.
pub fn apply_pipeline_to_value<F>(
    source: &serde_yaml::Value,
    pipeline: &PipelineConfig,
    js_runner: F,
) -> Result<PipelineCompileOutput, AppError>
where
    F: FnMut(&str, serde_yaml::Value, &str) -> Result<serde_yaml::Value, AppError>,
{
    apply_pipeline_to_value_with_root(source, pipeline, None, js_runner)
}

/// Apply all enabled steps of `pipeline` onto `source`, optionally resolving
/// `op: js` `with.file` paths safely inside `scripts_root` (with canonical
/// symlink-escape verification).
pub fn apply_pipeline_to_value_with_root<F>(
    source: &serde_yaml::Value,
    pipeline: &PipelineConfig,
    scripts_root: Option<&Path>,
    mut js_runner: F,
) -> Result<PipelineCompileOutput, AppError>
where
    F: FnMut(&str, serde_yaml::Value, &str) -> Result<serde_yaml::Value, AppError>,
{
    let mut ctx = PipelineCompileContext {
        scripts_root,
        node_resolver: None,
        uri_parser: None,
        managed_registry: None,
        js_runner: &mut js_runner,
    };
    apply_pipeline_with_context(source, pipeline, &mut ctx)
}

/// Apply all enabled steps of `pipeline` onto `source` using a full
/// [`PipelineCompileContext`] (node pool resolver, proxy URI parser, scripts root,
/// and JS runner), followed by full proxy-graph DFS cycle verification.
pub fn apply_pipeline_with_context(
    source: &serde_yaml::Value,
    pipeline: &PipelineConfig,
    ctx: &mut PipelineCompileContext<'_>,
) -> Result<PipelineCompileOutput, AppError> {
    pipeline.validate()?;
    let mut root = source.as_mapping().cloned().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        )
    })?;
    let mut warnings = Vec::new();
    let mut fallback_registry = ManagedProxyRegistry::default();
    let managed_node_ids: &mut BTreeMap<String, String> = match ctx.managed_registry.as_deref_mut()
    {
        Some(registry) => &mut registry.node_ids,
        None => &mut fallback_registry.node_ids,
    };
    let mut local_step_nodes: HashMap<String, String> = HashMap::new();

    for step in &pipeline.steps {
        if !step.enabled {
            continue;
        }
        match &step.op {
            PipelineOp::ProxyNode(op) => {
                apply_proxy_node(
                    &mut root,
                    step,
                    op,
                    ctx.node_resolver,
                    ctx.uri_parser,
                    managed_node_ids,
                    &mut local_step_nodes,
                    &mut warnings,
                )?;
            }
            PipelineOp::ChainProvider(op) => {
                apply_chain_provider(&mut root, step, op, &mut warnings)?;
            }
            PipelineOp::UpsertGroup(op) => apply_upsert_group(&mut root, op)?,
            PipelineOp::FilterGroup(op) => {
                apply_filter_group(&mut root, step, op, &mut warnings)?;
            }
            PipelineOp::PrependRules(op) => apply_prepend_rules(&mut root, &op.rules)?,
            PipelineOp::AppendRules(op) => apply_append_rules(&mut root, &op.rules)?,
            PipelineOp::RemoveRules(op) => apply_remove_rules(&mut root, op)?,
            PipelineOp::RawYaml(op) => apply_raw_yaml(&mut root, op)?,
            PipelineOp::Js(op) => {
                apply_js_step(&mut root, step, op, ctx.scripts_root, ctx.js_runner)?;
            }
        }
    }

    let compiled = serde_yaml::Value::Mapping(root);
    validate_proxy_graph_acyclic(&compiled)?;

    Ok(PipelineCompileOutput {
        value: compiled,
        warnings,
    })
}

/// Compute the runtime default human-readable proxy name (`PROTO · server:port`).
pub fn compute_auto_proxy_name(proxy: &serde_yaml::Mapping) -> String {
    let proto = proxy
        .get(yaml_key("type"))
        .and_then(serde_yaml::Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "PROXY".to_owned());
    let server = proxy
        .get(yaml_key("server"))
        .and_then(serde_yaml::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown");
    let port = proxy.get(yaml_key("port")).and_then(|val| {
        val.as_u64()
            .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    });
    match port {
        Some(port) => format!("{proto} · {server}:{port}"),
        None => format!("{proto} · {server}"),
    }
}

/// Return true if `rule` is a Clash/Mihomo `MATCH` fallback rule (e.g. `MATCH,DIRECT`).
pub fn is_match_rule(rule: &str) -> bool {
    let first = rule.split(',').next().unwrap_or("").trim();
    first.eq_ignore_ascii_case("MATCH")
}

/// Compute a canonical full-rule deduplication key that preserves target and
/// extra parameters (such as `no-resolve`), ensuring two rules with different
/// targets or options are never collapsed into one.
pub fn canonical_full_rule_key(rule: &str) -> String {
    let tokens = split_rule_tokens(rule);
    if tokens.is_empty() {
        return String::new();
    }
    let kind = tokens[0].trim().to_ascii_uppercase();
    let case_insensitive_payload = matches!(
        kind.as_str(),
        "DOMAIN"
            | "DOMAIN-SUFFIX"
            | "DOMAIN-KEYWORD"
            | "IP-CIDR"
            | "IP-CIDR6"
            | "SRC-IP-CIDR"
            | "GEOIP"
            | "GEOSITE"
    );
    let mut normalized = Vec::with_capacity(tokens.len());
    normalized.push(kind.clone());
    for (idx, token) in tokens.iter().enumerate().skip(1) {
        let trimmed = token.trim();
        let part = if (idx == 1 && case_insensitive_payload)
            || idx >= 3
            || (idx >= 2 && matches!(kind.as_str(), "MATCH" | "FINAL"))
        {
            trimmed.to_ascii_lowercase()
        } else {
            trimmed.to_owned()
        };
        normalized.push(part);
    }
    normalized.join(",")
}

pub(crate) fn split_rule_tokens(rule: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in rule.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                tokens.push(&rule[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    tokens.push(&rule[start..]);
    tokens
}

fn yaml_key(name: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(name.to_owned())
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum ManagedNodeKey {
    NodeId(String),
    StepId(String),
}

#[allow(clippy::too_many_arguments)]
fn apply_proxy_node(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &ProxyNodeOp,
    node_resolver: Option<&NodeResolverFn<'_>>,
    uri_parser: Option<&UriParserFn<'_>>,
    managed_node_ids: &mut BTreeMap<String, String>,
    local_step_nodes: &mut HashMap<String, String>,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    if let ProxyNodeTarget::Proxy(static_name) = &op.target {
        return apply_proxy_node_static(root, step, op, static_name, warnings);
    }

    let (managed_key, stable_suffix, mut proxy_map, resolved_default_name) = match &op.target {
        ProxyNodeTarget::NodeId(node_id) => {
            let Some(resolver) = node_resolver else {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "proxy-node step '{}' targets node-id '{}', but no node pool resolver is configured",
                        step.id, node_id
                    ),
                ));
            };
            match resolver(node_id) {
                Ok(resolved) => (
                    ManagedNodeKey::NodeId(node_id.clone()),
                    node_id.as_str(),
                    resolved.proxy,
                    Some(resolved.effective_name),
                ),
                Err(err) if err.code == ErrorCode::NotFound => {
                    return handle_missing_target(
                        step,
                        format!(
                            "proxy-node step '{}' target node-id '{}' not found in node pool",
                            step.id, node_id
                        ),
                        warnings,
                    );
                }
                Err(err) => return Err(err),
            }
        }
        ProxyNodeTarget::Inline(inline_map) => {
            if inline_map.contains_key(yaml_key("dialer-proxy")) && op.dialer.is_some() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "proxy-node cannot specify both 'target.inline.dialer-proxy' and 'with.dialer'",
                ));
            }
            (
                ManagedNodeKey::StepId(step.id.clone()),
                step.id.as_str(),
                inline_map.clone(),
                None,
            )
        }
        ProxyNodeTarget::Uri(raw_uri) => {
            let Some(parser) = uri_parser else {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "proxy-node step '{}' targets a proxy URI, but no URI parser is configured",
                        step.id
                    ),
                ));
            };
            let resolved = parser(raw_uri)?;
            (
                ManagedNodeKey::StepId(step.id.clone()),
                step.id.as_str(),
                resolved.proxy,
                Some(resolved.effective_name),
            )
        }
        ProxyNodeTarget::Proxy(_) => unreachable!("handled above"),
    };

    let previous_name = match &managed_key {
        ManagedNodeKey::NodeId(node_id) => managed_node_ids.get(node_id).cloned(),
        ManagedNodeKey::StepId(step_id) => local_step_nodes.get(step_id).cloned(),
    };
    let effective_name = if let Some(prev) = &previous_name
        && op.alias.is_none()
    {
        prev.clone()
    } else {
        let base_name = op
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                resolved_default_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| {
                proxy_map
                    .get(yaml_key("name"))
                    .and_then(serde_yaml::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| compute_auto_proxy_name(&proxy_map));
        disambiguate_proxy_name(&base_name, stable_suffix, root, previous_name.as_deref())
    };

    let effective_dialer = op.dialer.clone().or_else(|| {
        proxy_map
            .get(yaml_key("dialer-proxy"))
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    });

    if let Some(dialer) = &effective_dialer {
        if dialer.as_str() == effective_name || previous_name.as_deref() == Some(dialer.as_str()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("proxy chain cycle detected: {effective_name} -> {effective_name}"),
            ));
        }
        if !outbound_target_exists(root, dialer) {
            return handle_missing_target(
                step,
                format!(
                    "proxy-node step '{}' dialer '{}' not found in proxies or proxy-groups",
                    step.id, dialer
                ),
                warnings,
            );
        }
    }

    proxy_map.insert(
        yaml_key("name"),
        serde_yaml::Value::String(effective_name.clone()),
    );
    if let Some(dialer) = &op.dialer {
        proxy_map.insert(
            yaml_key("dialer-proxy"),
            serde_yaml::Value::String(dialer.clone()),
        );
    }

    let proxies_key = yaml_key("proxies");
    let mut proxies = take_sequence_or_empty(root, &proxies_key, "proxies", "proxy-node")?;

    let existing_idx = previous_name.as_deref().and_then(|prev| {
        proxies.iter().position(|item| {
            item.as_mapping()
                .and_then(|map| map.get(yaml_key("name")))
                .and_then(serde_yaml::Value::as_str)
                == Some(prev)
        })
    });

    if let Some(idx) = existing_idx {
        // Preserve any previously attached `dialer-proxy` on the managed instance when
        // a subsequent idempotent `proxy-node` step omits `with.dialer`.
        if op.dialer.is_none()
            && !proxy_map.contains_key(yaml_key("dialer-proxy"))
            && let Some(prev_dialer) = proxies[idx]
                .as_mapping()
                .and_then(|map| map.get(yaml_key("dialer-proxy")))
                .cloned()
        {
            proxy_map.insert(yaml_key("dialer-proxy"), prev_dialer);
        }
        proxies[idx] = serde_yaml::Value::Mapping(proxy_map);
    } else {
        proxies.push(serde_yaml::Value::Mapping(proxy_map));
    }

    root.insert(proxies_key, serde_yaml::Value::Sequence(proxies));
    if let Some(prev) = &previous_name
        && prev != &effective_name
    {
        rename_proxy_references(root, prev, &effective_name);
    }
    match managed_key {
        ManagedNodeKey::NodeId(node_id) => {
            managed_node_ids.insert(node_id, effective_name.clone());
        }
        ManagedNodeKey::StepId(step_id) => {
            local_step_nodes.insert(step_id, effective_name.clone());
        }
    }

    inject_proxy_into_groups(
        root,
        step,
        &effective_name,
        &op.groups,
        op.position,
        warnings,
    )
}

fn apply_proxy_node_static(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &ProxyNodeOp,
    static_name: &str,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    let proxies_key = yaml_key("proxies");
    let existing_idx = match root.get(&proxies_key) {
        None | Some(serde_yaml::Value::Null) => {
            return handle_missing_target(
                step,
                format!(
                    "proxy-node step '{}' target proxy '{}' not found (no proxies in config)",
                    step.id, static_name
                ),
                warnings,
            );
        }
        Some(serde_yaml::Value::Sequence(proxies)) => proxies.iter().position(|item| {
            item.as_mapping()
                .and_then(|map| map.get(yaml_key("name")))
                .and_then(serde_yaml::Value::as_str)
                == Some(static_name)
        }),
        Some(_) => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "proxy-node requires top-level 'proxies' to be a sequence",
            ));
        }
    };

    let Some(idx) = existing_idx else {
        return handle_missing_target(
            step,
            format!(
                "proxy-node step '{}' target proxy '{}' not found in proxies",
                step.id, static_name
            ),
            warnings,
        );
    };

    let is_clone = op
        .alias
        .as_deref()
        .is_some_and(|alias| alias != static_name);
    let effective_name = match &op.alias {
        Some(alias) if alias != static_name => disambiguate_proxy_name(alias, &step.id, root, None),
        _ => static_name.to_owned(),
    };

    if let Some(dialer) = &op.dialer {
        if dialer.as_str() == effective_name {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("proxy chain cycle detected: {effective_name} -> {effective_name}"),
            ));
        }
        if !outbound_target_exists(root, dialer) {
            return handle_missing_target(
                step,
                format!(
                    "proxy-node step '{}' dialer '{}' not found in proxies or proxy-groups",
                    step.id, dialer
                ),
                warnings,
            );
        }
    }

    if let Some(proxies) = root
        .get_mut(&proxies_key)
        .and_then(serde_yaml::Value::as_sequence_mut)
    {
        if is_clone {
            if let Some(mut cloned_map) = proxies[idx].as_mapping().cloned() {
                cloned_map.insert(
                    yaml_key("name"),
                    serde_yaml::Value::String(effective_name.clone()),
                );
                if let Some(dialer) = &op.dialer {
                    cloned_map.insert(
                        yaml_key("dialer-proxy"),
                        serde_yaml::Value::String(dialer.clone()),
                    );
                }
                proxies.push(serde_yaml::Value::Mapping(cloned_map));
            }
        } else if let Some(entry_map) = proxies[idx].as_mapping_mut()
            && let Some(dialer) = &op.dialer
        {
            entry_map.insert(
                yaml_key("dialer-proxy"),
                serde_yaml::Value::String(dialer.clone()),
            );
        }
    }

    inject_proxy_into_groups(
        root,
        step,
        &effective_name,
        &op.groups,
        op.position,
        warnings,
    )
}

/// Deterministically disambiguate a managed proxy name against reserved names,
/// existing static proxies, and existing proxy-groups using the stable `node_id`
/// or `step.id` suffix (falling back to `-2`, `-3`, ... if that also collides).
fn disambiguate_proxy_name(
    candidate: &str,
    stable_suffix: &str,
    root: &serde_yaml::Mapping,
    exclude_self: Option<&str>,
) -> String {
    let mut occupied: HashSet<&str> = HashSet::new();
    if let Some(proxies) = root
        .get(yaml_key("proxies"))
        .and_then(serde_yaml::Value::as_sequence)
    {
        for item in proxies {
            if let Some(name) = item
                .as_mapping()
                .and_then(|map| map.get(yaml_key("name")))
                .and_then(serde_yaml::Value::as_str)
                && Some(name) != exclude_self
            {
                occupied.insert(name);
            }
        }
    }
    if let Some(groups) = root
        .get(yaml_key("proxy-groups"))
        .and_then(serde_yaml::Value::as_sequence)
    {
        for item in groups {
            if let Some(name) = item
                .as_mapping()
                .and_then(|map| map.get(yaml_key("name")))
                .and_then(serde_yaml::Value::as_str)
            {
                occupied.insert(name);
            }
        }
    }

    let is_taken = |name: &str| is_reserved_proxy_name(name) || occupied.contains(name);

    if !is_taken(candidate) {
        return candidate.to_owned();
    }
    let with_suffix = format!("{candidate} ({stable_suffix})");
    if !is_taken(&with_suffix) {
        return with_suffix;
    }
    let mut counter = 2usize;
    loop {
        let numbered = format!("{candidate} ({stable_suffix}-{counter})");
        if !is_taken(&numbered) {
            return numbered;
        }
        counter += 1;
    }
}

fn outbound_target_exists(root: &serde_yaml::Mapping, target: &str) -> bool {
    let in_proxies = root
        .get(yaml_key("proxies"))
        .and_then(serde_yaml::Value::as_sequence)
        .is_some_and(|items| {
            items.iter().any(|item| {
                item.as_mapping()
                    .and_then(|map| map.get(yaml_key("name")))
                    .and_then(serde_yaml::Value::as_str)
                    == Some(target)
            })
        });
    if in_proxies {
        return true;
    }
    root.get(yaml_key("proxy-groups"))
        .and_then(serde_yaml::Value::as_sequence)
        .is_some_and(|items| {
            items.iter().any(|item| {
                item.as_mapping()
                    .and_then(|map| map.get(yaml_key("name")))
                    .and_then(serde_yaml::Value::as_str)
                    == Some(target)
            })
        })
}

fn rename_proxy_references(root: &mut serde_yaml::Mapping, old_name: &str, new_name: &str) {
    if let Some(proxies) = root
        .get_mut(yaml_key("proxies"))
        .and_then(serde_yaml::Value::as_sequence_mut)
    {
        for item in proxies {
            if let Some(map) = item.as_mapping_mut()
                && map
                    .get(yaml_key("dialer-proxy"))
                    .and_then(serde_yaml::Value::as_str)
                    == Some(old_name)
            {
                map.insert(
                    yaml_key("dialer-proxy"),
                    serde_yaml::Value::String(new_name.to_owned()),
                );
            }
        }
    }
    if let Some(groups) = root
        .get_mut(yaml_key("proxy-groups"))
        .and_then(serde_yaml::Value::as_sequence_mut)
    {
        for item in groups {
            if let Some(map) = item.as_mapping_mut()
                && let Some(members) = map
                    .get_mut(yaml_key("proxies"))
                    .and_then(serde_yaml::Value::as_sequence_mut)
            {
                for member in members {
                    if member.as_str() == Some(old_name) {
                        *member = serde_yaml::Value::String(new_name.to_owned());
                    }
                }
            }
        }
    }
}

fn group_has_include_all_proxies(group_map: &serde_yaml::Mapping) -> bool {
    ["include-all", "include-all-proxies"].iter().any(|key| {
        group_map
            .get(yaml_key(key))
            .and_then(serde_yaml::Value::as_bool)
            .unwrap_or(false)
    })
}

fn inject_proxy_into_groups(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    proxy_name: &str,
    target_groups: &[String],
    position: RulePosition,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    if target_groups.is_empty() {
        return Ok(());
    }
    let groups_key = yaml_key("proxy-groups");
    if matches!(root.get(&groups_key), None | Some(serde_yaml::Value::Null)) {
        for group_name in target_groups {
            handle_missing_target(
                step,
                format!(
                    "proxy-node step '{}' target group '{}' not found (no proxy-groups in config)",
                    step.id, group_name
                ),
                warnings,
            )?;
        }
        return Ok(());
    }
    let Some(groups) = root
        .get_mut(&groups_key)
        .and_then(serde_yaml::Value::as_sequence_mut)
    else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "proxy-node requires top-level 'proxy-groups' to be a sequence",
        ));
    };

    for group_name in target_groups {
        let Some(group_entry) = groups.iter_mut().find(|item| {
            item.as_mapping()
                .and_then(|map| map.get(yaml_key("name")))
                .and_then(serde_yaml::Value::as_str)
                == Some(group_name.as_str())
        }) else {
            handle_missing_target(
                step,
                format!(
                    "proxy-node step '{}' target group '{}' not found in proxy-groups",
                    step.id, group_name
                ),
                warnings,
            )?;
            continue;
        };

        let Some(group_map) = group_entry.as_mapping_mut() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("proxy group '{group_name}' entry must be a YAML mapping"),
            ));
        };

        if group_has_include_all_proxies(group_map) {
            continue;
        }

        let proxies_field = yaml_key("proxies");
        let mut members = match group_map.remove(&proxies_field) {
            None | Some(serde_yaml::Value::Null) => Vec::new(),
            Some(serde_yaml::Value::Sequence(seq)) => seq,
            Some(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("proxy group '{group_name}' field 'proxies' must be a sequence"),
                ));
            }
        };

        let already_present = members.iter().any(|item| item.as_str() == Some(proxy_name));
        if !already_present {
            let entry = serde_yaml::Value::String(proxy_name.to_owned());
            match position {
                RulePosition::Prepend => members.insert(0, entry),
                RulePosition::Append => members.push(entry),
            }
        }
        group_map.insert(proxies_field, serde_yaml::Value::Sequence(members));
    }

    Ok(())
}

fn apply_chain_provider(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &ChainProviderOp,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    let providers_key = yaml_key("proxy-providers");
    let provider_key = yaml_key(&op.provider);

    match root.get(&providers_key) {
        None | Some(serde_yaml::Value::Null) => {
            return handle_missing_target(
                step,
                format!(
                    "chain-provider target '{}' not found (no proxy-providers in config)",
                    op.provider
                ),
                warnings,
            );
        }
        Some(serde_yaml::Value::Mapping(providers_map)) => match providers_map.get(&provider_key) {
            None | Some(serde_yaml::Value::Null) => {
                return handle_missing_target(
                    step,
                    format!(
                        "chain-provider target '{}' not found in proxy-providers",
                        op.provider
                    ),
                    warnings,
                );
            }
            Some(serde_yaml::Value::Mapping(_)) => {}
            Some(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "proxy-provider '{}' entry must be a YAML mapping",
                        op.provider
                    ),
                ));
            }
        },
        Some(_) => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "chain-provider requires top-level 'proxy-providers' to be a mapping",
            ));
        }
    }

    if let Some(dialer) = &op.dialer
        && !outbound_target_exists(root, dialer)
    {
        return handle_missing_target(
            step,
            format!(
                "chain-provider '{}' dialer '{}' not found in proxies or proxy-groups",
                op.provider, dialer
            ),
            warnings,
        );
    }

    let provider_map = root
        .get_mut(&providers_key)
        .and_then(serde_yaml::Value::as_mapping_mut)
        .and_then(|providers| providers.get_mut(&provider_key))
        .and_then(serde_yaml::Value::as_mapping_mut)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "proxy-provider '{}' entry must be a YAML mapping",
                    op.provider
                ),
            )
        })?;

    let override_key = yaml_key("override");
    let mut override_map = match provider_map.remove(&override_key) {
        None | Some(serde_yaml::Value::Null) => serde_yaml::Mapping::new(),
        Some(serde_yaml::Value::Mapping(map)) => map,
        Some(_) => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "proxy-provider '{}' field 'override' must be a YAML mapping",
                    op.provider
                ),
            ));
        }
    };

    let override_expr_key = yaml_key("override-expr");
    let has_upstream_override_expr =
        override_map
            .get(&override_expr_key)
            .is_some_and(|val| match val {
                serde_yaml::Value::Null => false,
                serde_yaml::Value::String(s) => !s.trim().is_empty(),
                serde_yaml::Value::Sequence(items) => !items.is_empty(),
                _ => true,
            });
    if op.dialer.is_some() && op.override_expr.is_none() && has_upstream_override_expr {
        warnings.push(PipelineWarning {
            step_id: step.id.clone(),
            message: format!(
                "chain-provider '{}' set 'override.dialer-proxy', but upstream 'override.override-expr' is already present and evaluates after 'override.dialer-proxy' in Mihomo v1.19.36",
                op.provider
            ),
        });
    }

    if let Some(dialer) = &op.dialer {
        override_map.insert(
            yaml_key("dialer-proxy"),
            serde_yaml::Value::String(dialer.clone()),
        );
    }
    if let Some(expr) = &op.override_expr {
        // Mihomo v1.19.36 parses `proxy-providers.<name>.override.override-expr` as
        // `[]provider.OverrideExpr` (a YAML sequence of expression strings).
        override_map.insert(
            override_expr_key,
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(expr.clone())]),
        );
    }

    provider_map.insert(override_key, serde_yaml::Value::Mapping(override_map));
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
enum ProxyGraphNode {
    Outbound(String),
    Provider(String),
}

impl ProxyGraphNode {
    fn display(&self) -> String {
        match self {
            Self::Outbound(name) => name.clone(),
            Self::Provider(name) => format!("use:{name}"),
        }
    }
}

#[derive(Default)]
struct GraphNeighbors {
    // DFS must visit the first occurrence of each edge in source order.
    ordered: Vec<ProxyGraphNode>,
    seen: HashSet<ProxyGraphNode>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum DfsState {
    Visiting,
    Visited,
}

/// Run full 3-color DFS cycle detection across top-level `proxies` (`dialer-proxy`
/// edges), `proxy-groups` (`proxies`, `use`, and `include-all*` edges), and
/// `proxy-providers` (`override.dialer-proxy` / `dialer-proxy` edges).
///
/// Rejects direct and indirect cycles (such as `A -> A`, `A -> B -> A`,
/// `A -> G -> A`, and `G -> use:P -> G`) with a human-readable cycle path.
pub fn validate_proxy_graph_acyclic(doc: &serde_yaml::Value) -> Result<(), AppError> {
    let Some(root) = doc.as_mapping() else {
        return Ok(());
    };

    let mut adj: BTreeMap<ProxyGraphNode, GraphNeighbors> = BTreeMap::new();
    let mut static_proxy_names: Vec<String> = Vec::new();
    let mut provider_names: Vec<String> = Vec::new();

    if let Some(proxies) = root
        .get(yaml_key("proxies"))
        .and_then(serde_yaml::Value::as_sequence)
    {
        for item in proxies {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            let Some(name) = map
                .get(yaml_key("name"))
                .and_then(serde_yaml::Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            static_proxy_names.push(name.to_owned());
            if let Some(dialer) = map
                .get(yaml_key("dialer-proxy"))
                .and_then(serde_yaml::Value::as_str)
                .filter(|s| !s.is_empty())
            {
                push_graph_edge(
                    &mut adj,
                    ProxyGraphNode::Outbound(name.to_owned()),
                    ProxyGraphNode::Outbound(dialer.to_owned()),
                );
            }
        }
    }

    if let Some(providers) = root
        .get(yaml_key("proxy-providers"))
        .and_then(serde_yaml::Value::as_mapping)
    {
        for (raw_name, val) in providers {
            let Some(prov_name) = raw_name.as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            provider_names.push(prov_name.to_owned());
            let Some(prov_map) = val.as_mapping() else {
                continue;
            };
            let override_map = prov_map
                .get(yaml_key("override"))
                .and_then(serde_yaml::Value::as_mapping);
            // Mihomo v1.19.36 precedence: `override.dialer-proxy` overrides provider-level
            // `dialer-proxy`; only count the effective active dialer edge.
            let effective_dialer = override_map
                .and_then(|ov| ov.get(yaml_key("dialer-proxy")))
                .and_then(serde_yaml::Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    prov_map
                        .get(yaml_key("dialer-proxy"))
                        .and_then(serde_yaml::Value::as_str)
                        .filter(|s| !s.is_empty())
                });
            if let Some(dialer) = effective_dialer {
                push_graph_edge(
                    &mut adj,
                    ProxyGraphNode::Provider(prov_name.to_owned()),
                    ProxyGraphNode::Outbound(dialer.to_owned()),
                );
            }
            // Inspect `override.override-expr` entries for any `dialer-proxy` assignment
            // targets so cyclic expression-driven dialer chains are rejected cleanly.
            if let Some(expr_val) = override_map.and_then(|ov| ov.get(yaml_key("override-expr"))) {
                let mut exprs: Vec<&str> = Vec::new();
                match expr_val {
                    serde_yaml::Value::String(s) => exprs.push(s.as_str()),
                    serde_yaml::Value::Sequence(items) => {
                        for item in items {
                            if let Some(s) = item.as_str() {
                                exprs.push(s);
                            }
                        }
                    }
                    _ => {}
                }
                for expr in exprs {
                    for target in extract_override_expr_dialer_targets(expr) {
                        push_graph_edge(
                            &mut adj,
                            ProxyGraphNode::Provider(prov_name.to_owned()),
                            ProxyGraphNode::Outbound(target),
                        );
                    }
                }
            }
        }
    }

    if let Some(groups) = root
        .get(yaml_key("proxy-groups"))
        .and_then(serde_yaml::Value::as_sequence)
    {
        for item in groups {
            let Some(group_map) = item.as_mapping() else {
                continue;
            };
            let Some(group_name) = group_map
                .get(yaml_key("name"))
                .and_then(serde_yaml::Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let from = ProxyGraphNode::Outbound(group_name.to_owned());

            if let Some(members) = group_map
                .get(yaml_key("proxies"))
                .and_then(serde_yaml::Value::as_sequence)
            {
                for member in members {
                    if let Some(member_name) = member.as_str().filter(|s| !s.is_empty()) {
                        push_graph_edge(
                            &mut adj,
                            from.clone(),
                            ProxyGraphNode::Outbound(member_name.to_owned()),
                        );
                    }
                }
            }

            if let Some(use_list) = group_map
                .get(yaml_key("use"))
                .and_then(serde_yaml::Value::as_sequence)
            {
                for prov in use_list {
                    if let Some(prov_name) = prov.as_str().filter(|s| !s.is_empty()) {
                        push_graph_edge(
                            &mut adj,
                            from.clone(),
                            ProxyGraphNode::Provider(prov_name.to_owned()),
                        );
                    }
                }
            }

            let include_all = group_map
                .get(yaml_key("include-all"))
                .and_then(serde_yaml::Value::as_bool)
                .unwrap_or(false);
            let include_all_proxies = include_all
                || group_map
                    .get(yaml_key("include-all-proxies"))
                    .and_then(serde_yaml::Value::as_bool)
                    .unwrap_or(false);
            let include_all_providers = include_all
                || group_map
                    .get(yaml_key("include-all-providers"))
                    .and_then(serde_yaml::Value::as_bool)
                    .unwrap_or(false);

            if include_all_proxies {
                let include_res = compile_mihomo_filter_regexes(
                    group_map
                        .get(yaml_key("filter"))
                        .and_then(serde_yaml::Value::as_str),
                );
                let exclude_res = compile_mihomo_filter_regexes(
                    group_map
                        .get(yaml_key("exclude-filter"))
                        .and_then(serde_yaml::Value::as_str),
                );
                for proxy_name in &static_proxy_names {
                    let included = include_res
                        .as_ref()
                        .is_none_or(|res| res.iter().any(|re| re.is_match(proxy_name)));
                    let excluded = exclude_res
                        .as_ref()
                        .is_some_and(|res| res.iter().any(|re| re.is_match(proxy_name)));
                    if included && !excluded {
                        push_graph_edge(
                            &mut adj,
                            from.clone(),
                            ProxyGraphNode::Outbound(proxy_name.clone()),
                        );
                    }
                }
            }

            if include_all_providers {
                for prov_name in &provider_names {
                    push_graph_edge(
                        &mut adj,
                        from.clone(),
                        ProxyGraphNode::Provider(prov_name.clone()),
                    );
                }
            }
        }
    }

    let mut state: HashMap<ProxyGraphNode, DfsState> = HashMap::with_capacity(adj.len());
    let mut stack: Vec<ProxyGraphNode> = Vec::new();
    for node in adj.keys() {
        if state.contains_key(node) {
            continue;
        }
        if let Some(cycle) = dfs_find_proxy_cycle(node, &adj, &mut state, &mut stack) {
            let path = cycle
                .iter()
                .map(ProxyGraphNode::display)
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("proxy chain cycle detected: {path}"),
            ));
        }
    }

    Ok(())
}

/// Compile a Mihomo v1.19.36 `filter` / `exclude-filter` pattern, where backtick
/// `` ` `` separates OR-alternative regular expressions.
fn compile_mihomo_filter_regexes(raw: Option<&str>) -> Option<Vec<regex::Regex>> {
    let raw = raw.filter(|s| !s.is_empty())?;
    let mut compiled = Vec::new();
    for part in raw.split('`') {
        match compile_regex(part, false) {
            Ok(re) => compiled.push(re),
            Err(_) => return None,
        }
    }
    if compiled.is_empty() {
        None
    } else {
        Some(compiled)
    }
}

/// Extract quoted string targets assigned to `dialer-proxy` inside a Mihomo
/// `override-expr` expression (e.g. `.["dialer-proxy"] = "GroupG"` or
/// `."dialer-proxy" |= 'GroupG'`), ignoring equality comparisons (`==` / `!=`).
fn extract_override_expr_dialer_targets(expr: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let needle = "dialer-proxy";
    let mut search_start = 0usize;

    while let Some(rel) = expr[search_start..].find(needle) {
        let after_key = search_start + rel + needle.len();
        search_start = after_key;
        let bytes = expr.as_bytes();
        let mut cursor = after_key;

        if cursor < bytes.len() && matches!(bytes[cursor], b'"' | b'\'') {
            cursor += 1;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b']' {
            cursor += 1;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        if cursor + 1 < bytes.len() && bytes[cursor] == b'|' && bytes[cursor + 1] == b'=' {
            cursor += 2;
        } else if cursor < bytes.len() && bytes[cursor] == b'=' {
            if cursor + 1 < bytes.len() && bytes[cursor + 1] == b'=' {
                continue;
            }
            cursor += 1;
        } else {
            continue;
        }

        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || !matches!(bytes[cursor], b'"' | b'\'') {
            continue;
        }
        let quote = bytes[cursor] as char;
        cursor += 1;
        let mut parsed = String::new();
        let mut escaped = false;
        let mut closed = false;
        for (offset, ch) in expr[cursor..].char_indices() {
            if escaped {
                parsed.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                search_start = cursor + offset + ch.len_utf8();
                closed = true;
                break;
            } else {
                parsed.push(ch);
            }
        }
        if closed && !parsed.is_empty() && !targets.contains(&parsed) {
            targets.push(parsed);
        }
    }

    targets
}

fn push_graph_edge(
    adj: &mut BTreeMap<ProxyGraphNode, GraphNeighbors>,
    from: ProxyGraphNode,
    to: ProxyGraphNode,
) {
    let neighbors = adj.entry(from).or_default();
    if neighbors.seen.insert(to.clone()) {
        neighbors.ordered.push(to);
    }
}

fn dfs_find_proxy_cycle(
    node: &ProxyGraphNode,
    adj: &BTreeMap<ProxyGraphNode, GraphNeighbors>,
    state: &mut HashMap<ProxyGraphNode, DfsState>,
    stack: &mut Vec<ProxyGraphNode>,
) -> Option<Vec<ProxyGraphNode>> {
    state.insert(node.clone(), DfsState::Visiting);
    stack.push(node.clone());

    if let Some(neighbors) = adj.get(node) {
        for next in &neighbors.ordered {
            match state.get(next) {
                Some(DfsState::Visiting) => {
                    if let Some(start_idx) = stack.iter().position(|item| item == next) {
                        let mut cycle = stack[start_idx..].to_vec();
                        cycle.push(next.clone());
                        return Some(cycle);
                    }
                }
                Some(DfsState::Visited) => {}
                None => {
                    if let Some(cycle) = dfs_find_proxy_cycle(next, adj, state, stack) {
                        return Some(cycle);
                    }
                }
            }
        }
    }

    stack.pop();
    state.insert(node.clone(), DfsState::Visited);
    None
}

fn apply_upsert_group(root: &mut serde_yaml::Mapping, op: &UpsertGroupOp) -> Result<(), AppError> {
    let groups_key = yaml_key("proxy-groups");
    let mut groups = take_sequence_or_empty(root, &groups_key, "proxy-groups", "upsert-group")?;

    let existing_index = groups.iter().position(|item| {
        item.as_mapping()
            .and_then(|map| map.get(yaml_key("name")))
            .and_then(serde_yaml::Value::as_str)
            == Some(op.group.as_str())
    });

    if let Some(index) = existing_index {
        let Some(group_map) = groups[index].as_mapping_mut() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("proxy group '{}' entry must be a YAML mapping", op.group),
            ));
        };
        strip_incompatible_group_keys(group_map, op.r#type);
        group_map.insert(
            yaml_key("type"),
            serde_yaml::Value::String(op.r#type.as_str().into()),
        );
        apply_upsert_group_fields(group_map, op);
        if !group_has_effective_members(group_map) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "upsert-group '{}' resulted in an empty proxy group (no proxies, use, or include-all)",
                    op.group
                ),
            ));
        }
    } else {
        let mut group_map = serde_yaml::Mapping::new();
        group_map.insert(
            yaml_key("name"),
            serde_yaml::Value::String(op.group.clone()),
        );
        group_map.insert(
            yaml_key("type"),
            serde_yaml::Value::String(op.r#type.as_str().into()),
        );
        apply_upsert_group_fields(&mut group_map, op);
        if !group_has_effective_members(&group_map) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "upsert-group '{}' cannot create an empty proxy group (requires non-empty proxies or use)",
                    op.group
                ),
            ));
        }
        groups.push(serde_yaml::Value::Mapping(group_map));
    }

    root.insert(groups_key, serde_yaml::Value::Sequence(groups));
    Ok(())
}

fn strip_incompatible_group_keys(group_map: &mut serde_yaml::Mapping, new_type: ProxyGroupType) {
    if !new_type.supports_health_check() {
        for key in [
            "url",
            "interval",
            "lazy",
            "timeout",
            "max-failed-times",
            "expected-status",
        ] {
            group_map.remove(yaml_key(key));
        }
    }
    if new_type != ProxyGroupType::UrlTest {
        group_map.remove(yaml_key("tolerance"));
    }
    if new_type != ProxyGroupType::LoadBalance {
        group_map.remove(yaml_key("strategy"));
    }
    if new_type != ProxyGroupType::Smart {
        for key in [
            "uselightgbm",
            "collectdata",
            "policy-priority",
            "sample-rate",
            "prefer-asn",
        ] {
            group_map.remove(yaml_key(key));
        }
    }
}

fn apply_upsert_group_fields(group_map: &mut serde_yaml::Mapping, op: &UpsertGroupOp) {
    if let Some(proxies) = &op.proxies {
        if proxies.is_empty() {
            group_map.remove(yaml_key("proxies"));
        } else {
            let seq = proxies
                .iter()
                .map(|name| serde_yaml::Value::String(name.clone()))
                .collect();
            group_map.insert(yaml_key("proxies"), serde_yaml::Value::Sequence(seq));
        }
    }
    if let Some(providers) = &op.use_providers {
        if providers.is_empty() {
            group_map.remove(yaml_key("use"));
        } else {
            let seq = providers
                .iter()
                .map(|name| serde_yaml::Value::String(name.clone()))
                .collect();
            group_map.insert(yaml_key("use"), serde_yaml::Value::Sequence(seq));
        }
    }
    if let Some(pattern) = &op.include_regex {
        if pattern.is_empty() {
            group_map.remove(yaml_key("filter"));
        } else {
            group_map.insert(
                yaml_key("filter"),
                serde_yaml::Value::String(pattern.clone()),
            );
        }
    }
    if let Some(pattern) = &op.exclude_regex {
        if pattern.is_empty() {
            group_map.remove(yaml_key("exclude-filter"));
        } else {
            group_map.insert(
                yaml_key("exclude-filter"),
                serde_yaml::Value::String(pattern.clone()),
            );
        }
    }
    if let Some(url) = &op.url {
        if url.trim().is_empty() {
            group_map.remove(yaml_key("url"));
        } else {
            group_map.insert(yaml_key("url"), serde_yaml::Value::String(url.clone()));
        }
    }
    if let Some(interval) = op.interval {
        group_map.insert(
            yaml_key("interval"),
            serde_yaml::Value::Number(interval.into()),
        );
    }
}

fn group_has_dynamic_members(group_map: &serde_yaml::Mapping) -> bool {
    let has_use = group_map
        .get(yaml_key("use"))
        .and_then(serde_yaml::Value::as_sequence)
        .is_some_and(|items| !items.is_empty());
    let has_include_all = [
        "include-all",
        "include-all-proxies",
        "include-all-providers",
    ]
    .iter()
    .any(|key| {
        group_map
            .get(yaml_key(key))
            .and_then(serde_yaml::Value::as_bool)
            .unwrap_or(false)
    });
    has_use || has_include_all
}

fn group_has_effective_members(group_map: &serde_yaml::Mapping) -> bool {
    let has_proxies = group_map
        .get(yaml_key("proxies"))
        .and_then(serde_yaml::Value::as_sequence)
        .is_some_and(|items| !items.is_empty());
    has_proxies || group_has_dynamic_members(group_map)
}

fn apply_filter_group(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &FilterGroupOp,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    let groups_key = yaml_key("proxy-groups");
    let Some(groups_val) = root.get_mut(&groups_key) else {
        return handle_missing_target(
            step,
            format!(
                "filter-group target '{}' not found (no proxy-groups in config)",
                op.group
            ),
            warnings,
        );
    };
    let Some(groups) = groups_val.as_sequence_mut() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "filter-group requires top-level 'proxy-groups' to be a sequence",
        ));
    };

    let Some(group_entry) = groups.iter_mut().find(|item| {
        item.as_mapping()
            .and_then(|map| map.get(yaml_key("name")))
            .and_then(serde_yaml::Value::as_str)
            == Some(op.group.as_str())
    }) else {
        return handle_missing_target(
            step,
            format!(
                "filter-group target '{}' not found in proxy-groups",
                op.group
            ),
            warnings,
        );
    };

    let Some(group_map) = group_entry.as_mapping_mut() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("proxy group '{}' entry must be a YAML mapping", op.group),
        ));
    };

    let proxies_key = yaml_key("proxies");
    let mut members: Vec<String> = match group_map.get(&proxies_key) {
        None | Some(serde_yaml::Value::Null) => Vec::new(),
        Some(serde_yaml::Value::Sequence(items)) => {
            let mut parsed = Vec::with_capacity(items.len());
            for item in items {
                let Some(name) = item.as_str() else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "filter-group '{}' requires all 'proxies' entries to be strings",
                            op.group
                        ),
                    ));
                };
                parsed.push(name.to_owned());
            }
            parsed
        }
        Some(_) => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "filter-group '{}' requires 'proxies' field to be a sequence",
                    op.group
                ),
            ));
        }
    };

    // Strict 4-stage evaluation order: include-regex -> exclude-regex -> remove -> add.
    if let Some(include_pattern) = &op.include_regex {
        let regex = compile_regex(include_pattern, false)?;
        members.retain(|member| regex.is_match(member));
    }
    if let Some(exclude_pattern) = &op.exclude_regex {
        let regex = compile_regex(exclude_pattern, false)?;
        members.retain(|member| !regex.is_match(member));
    }
    if let Some(remove_list) = &op.remove {
        let remove_set: HashSet<&str> = remove_list.iter().map(String::as_str).collect();
        members.retain(|member| !remove_set.contains(member.as_str()));
    }
    if let Some(add_list) = &op.add {
        for candidate in add_list {
            if !members.iter().any(|existing| existing == candidate) {
                members.push(candidate.clone());
            }
        }
    }

    if members.is_empty() {
        if group_has_dynamic_members(group_map) {
            group_map.remove(&proxies_key);
            return Ok(());
        }
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "filter-group '{}' resulted in an empty member list",
                op.group
            ),
        ));
    }

    let next_seq = members.into_iter().map(serde_yaml::Value::String).collect();
    group_map.insert(proxies_key, serde_yaml::Value::Sequence(next_seq));
    Ok(())
}

fn handle_missing_target(
    step: &PipelineStep,
    message: String,
    warnings: &mut Vec<PipelineWarning>,
) -> Result<(), AppError> {
    match step.on_missing {
        OnMissing::Error => Err(AppError::new(ErrorCode::ValidationFailed, message)),
        OnMissing::Warn => {
            warnings.push(PipelineWarning {
                step_id: step.id.clone(),
                message,
            });
            Ok(())
        }
    }
}

fn apply_prepend_rules(
    root: &mut serde_yaml::Mapping,
    incoming: &[String],
) -> Result<(), AppError> {
    if incoming.is_empty() {
        return Ok(());
    }
    let rules_key = yaml_key("rules");
    let existing = take_sequence_or_empty(root, &rules_key, "rules", "prepend-rules")?;

    let mut seen = HashSet::with_capacity(incoming.len() + existing.len());
    let mut merged = Vec::with_capacity(incoming.len() + existing.len());

    for rule in incoming {
        let canonical = canonical_full_rule_key(rule);
        if seen.insert(canonical) {
            merged.push(serde_yaml::Value::String(rule.clone()));
        }
    }
    for item in existing {
        if let Some(rule_str) = item.as_str() {
            let canonical = canonical_full_rule_key(rule_str);
            if !seen.insert(canonical) {
                continue;
            }
        }
        merged.push(item);
    }

    root.insert(rules_key, serde_yaml::Value::Sequence(merged));
    Ok(())
}

fn apply_append_rules(root: &mut serde_yaml::Mapping, incoming: &[String]) -> Result<(), AppError> {
    if incoming.is_empty() {
        return Ok(());
    }
    let rules_key = yaml_key("rules");
    let mut existing = take_sequence_or_empty(root, &rules_key, "rules", "append-rules")?;

    let match_indices: Vec<usize> = existing
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| item.as_str().filter(|s| is_match_rule(s)).map(|_| idx))
        .collect();

    let has_trailing_match = !match_indices.is_empty();
    let insert_at = match match_indices.as_slice() {
        [] => existing.len(),
        [only] if *only == existing.len() - 1 => *only,
        [only] => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "append-rules anchor ambiguity: MATCH rule at index {only} is not the last rule (total {} rules)",
                    existing.len()
                ),
            ));
        }
        many => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "append-rules anchor ambiguity: found {} MATCH rules in rules list; expected at most one trailing MATCH rule",
                    many.len()
                ),
            ));
        }
    };

    let incoming_match_indices: Vec<usize> = incoming
        .iter()
        .enumerate()
        .filter_map(|(idx, rule)| is_match_rule(rule).then_some(idx))
        .collect();
    if !incoming_match_indices.is_empty() {
        if has_trailing_match {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "append-rules cannot add a MATCH rule when the rules list already ends with a MATCH rule",
            ));
        }
        if incoming_match_indices.as_slice() != [incoming.len() - 1] {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "append-rules incoming MATCH rule must be the sole final rule",
            ));
        }
    }

    let mut seen: HashSet<String> = existing
        .iter()
        .filter_map(|item| item.as_str().map(canonical_full_rule_key))
        .collect();

    let mut to_insert = Vec::with_capacity(incoming.len());
    for rule in incoming {
        let canonical = canonical_full_rule_key(rule);
        if seen.insert(canonical) {
            to_insert.push(serde_yaml::Value::String(rule.clone()));
        }
    }

    let tail = existing.split_off(insert_at);
    existing.extend(to_insert);
    existing.extend(tail);
    root.insert(rules_key, serde_yaml::Value::Sequence(existing));
    Ok(())
}

fn apply_remove_rules(root: &mut serde_yaml::Mapping, op: &RemoveRulesOp) -> Result<(), AppError> {
    let rules_key = yaml_key("rules");
    if !root.contains_key(&rules_key) {
        return Ok(());
    }
    let existing = take_sequence_or_empty(root, &rules_key, "rules", "remove-rules")?;

    let exact_targets: HashSet<String> = op
        .rules
        .as_ref()
        .map(|rules| {
            rules
                .iter()
                .map(|rule| canonical_full_rule_key(rule))
                .collect()
        })
        .unwrap_or_default();
    let contains_targets: &[String] = op.contains.as_deref().unwrap_or(&[]);

    let mut kept = Vec::with_capacity(existing.len());
    for item in existing {
        let Some(rule_str) = item.as_str() else {
            kept.push(item);
            continue;
        };
        let matches_exact =
            !exact_targets.is_empty() && exact_targets.contains(&canonical_full_rule_key(rule_str));
        let matches_contains = contains_targets
            .iter()
            .any(|needle| rule_str.contains(needle.as_str()));

        if matches_exact || matches_contains {
            if is_match_rule(rule_str) && !op.allow_remove_match {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "remove-rules refused to remove MATCH fallback rule; set allow-remove-match: true to permit removing MATCH",
                ));
            }
            continue;
        }
        kept.push(item);
    }

    root.insert(rules_key, serde_yaml::Value::Sequence(kept));
    Ok(())
}

enum RawYamlListModifier {
    PrependRules(Vec<String>),
    AppendRules(Vec<String>),
    PrependSequence {
        target_key: &'static str,
        items: Vec<serde_yaml::Value>,
    },
    AppendSequence {
        target_key: &'static str,
        items: Vec<serde_yaml::Value>,
    },
}

fn apply_raw_yaml(root: &mut serde_yaml::Mapping, op: &RawYamlOp) -> Result<(), AppError> {
    let Some(mapping) = parse_raw_yaml_mapping(&op.yaml)? else {
        return Ok(());
    };

    let mut base_entries = Vec::new();
    let mut modifiers = Vec::new();

    for (raw_key, val) in mapping {
        let Some(key) = raw_key.as_str() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "invalid raw-yaml: top-level keys must be strings",
            ));
        };
        match key {
            "rules" | "prepend-rules" => {
                let rules = extract_raw_yaml_rules(key, val)?;
                if !rules.is_empty() {
                    modifiers.push(RawYamlListModifier::PrependRules(rules));
                }
            }
            "append-rules" => {
                let rules = extract_raw_yaml_rules(key, val)?;
                if !rules.is_empty() {
                    modifiers.push(RawYamlListModifier::AppendRules(rules));
                }
            }
            "prepend-proxies" => {
                let items = extract_raw_yaml_sequence(key, val)?;
                if !items.is_empty() {
                    modifiers.push(RawYamlListModifier::PrependSequence {
                        target_key: "proxies",
                        items,
                    });
                }
            }
            "append-proxies" => {
                let items = extract_raw_yaml_sequence(key, val)?;
                if !items.is_empty() {
                    modifiers.push(RawYamlListModifier::AppendSequence {
                        target_key: "proxies",
                        items,
                    });
                }
            }
            "prepend-proxy-groups" => {
                let items = extract_raw_yaml_sequence(key, val)?;
                if !items.is_empty() {
                    modifiers.push(RawYamlListModifier::PrependSequence {
                        target_key: "proxy-groups",
                        items,
                    });
                }
            }
            "append-proxy-groups" => {
                let items = extract_raw_yaml_sequence(key, val)?;
                if !items.is_empty() {
                    modifiers.push(RawYamlListModifier::AppendSequence {
                        target_key: "proxy-groups",
                        items,
                    });
                }
            }
            _ => {
                base_entries.push((key.to_owned(), val));
            }
        }
    }

    // Phase 1: base Set / Merge operations before list modifiers.
    for (key, val) in base_entries {
        let map_key = yaml_key(&key);
        if val.is_mapping() {
            match root.remove(&map_key) {
                None => {
                    root.insert(map_key, val);
                }
                Some(existing) => {
                    let merged = merge_values(existing, &val, &key)?;
                    root.insert(map_key, merged);
                }
            }
        } else {
            root.insert(map_key, val);
        }
    }

    // Phase 2: Prepend / Append modifiers.
    for modifier in modifiers {
        match modifier {
            RawYamlListModifier::PrependRules(rules) => apply_prepend_rules(root, &rules)?,
            RawYamlListModifier::AppendRules(rules) => apply_append_rules(root, &rules)?,
            RawYamlListModifier::PrependSequence { target_key, items } => {
                let map_key = yaml_key(target_key);
                let existing =
                    take_sequence_or_empty(root, &map_key, target_key, "raw-yaml prepend")?;
                let mut merged = items;
                merged.extend(existing);
                root.insert(map_key, serde_yaml::Value::Sequence(merged));
            }
            RawYamlListModifier::AppendSequence { target_key, items } => {
                let map_key = yaml_key(target_key);
                let mut existing =
                    take_sequence_or_empty(root, &map_key, target_key, "raw-yaml append")?;
                existing.extend(items);
                root.insert(map_key, serde_yaml::Value::Sequence(existing));
            }
        }
    }

    Ok(())
}

fn extract_raw_yaml_rules(field: &str, val: serde_yaml::Value) -> Result<Vec<String>, AppError> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let serde_yaml::Value::Sequence(items) = val else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid raw-yaml: '{field}' must be a sequence of rule strings"),
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(rule) = item.as_str() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid raw-yaml: '{field}' entries must be rule strings"),
            ));
        };
        validate_clash_rule_entry(&format!("raw-yaml.{field}"), rule)?;
        out.push(rule.to_owned());
    }
    Ok(out)
}

fn extract_raw_yaml_sequence(
    field: &str,
    val: serde_yaml::Value,
) -> Result<Vec<serde_yaml::Value>, AppError> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let serde_yaml::Value::Sequence(items) = val else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid raw-yaml: '{field}' must be a sequence"),
        ));
    };
    Ok(items)
}

fn apply_js_step(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &JsOp,
    scripts_root: Option<&Path>,
    js_runner: &mut JsRunnerFn<'_>,
) -> Result<(), AppError> {
    let code = match (&op.code, &op.file) {
        (Some(inline), None) => inline.clone(),
        (None, Some(rel_path)) => load_js_file_safely(&step.id, rel_path, scripts_root)?,
        _ => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("js step '{}' must specify either 'code' or 'file'", step.id),
            ));
        }
    };

    let reserved_before: Vec<(&str, Option<serde_yaml::Value>)> = RESERVED_PIPELINE_KEYS
        .iter()
        .map(|&key| (key, root.get(yaml_key(key)).cloned()))
        .collect();

    let next_value = js_runner(&code, serde_yaml::Value::Mapping(root.clone()), &step.id)?;
    let serde_yaml::Value::Mapping(next_map) = next_value else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{}' must return a YAML mapping", step.id),
        ));
    };

    for (key, before_val) in reserved_before {
        let after_val = next_map.get(yaml_key(key));
        if after_val != before_val.as_ref() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "js step '{}' is not permitted to mutate reserved runtime key '{key}'",
                    step.id
                ),
            ));
        }
    }

    *root = next_map;
    Ok(())
}

pub(crate) fn load_js_file_safely(
    step_id: &str,
    rel_path: &str,
    scripts_root: Option<&Path>,
) -> Result<String, AppError> {
    validate_safe_relative_js_path(rel_path)?;
    let Some(base_dir) = scripts_root else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "js step '{step_id}' references file '{rel_path}', but no scripts root directory is configured"
            ),
        ));
    };
    let canonical_base = fs::canonicalize(base_dir).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' scripts root is unavailable: {error}"),
        )
    })?;
    let candidate = canonical_base.join(rel_path);
    let canonical_target = fs::canonicalize(&candidate).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' cannot open file '{rel_path}': {error}"),
        )
    })?;
    if !canonical_target.starts_with(&canonical_base) {
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!("js step '{step_id}' file '{rel_path}' escapes the allowed scripts directory"),
        ));
    }
    let file = fs::File::open(&canonical_target).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' cannot read file '{rel_path}': {error}"),
        )
    })?;
    let mut bytes = Vec::new();
    file.take(PIPELINE_JS_CODE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("js step '{step_id}' failed reading '{rel_path}': {error}"),
            )
        })?;
    if bytes.len() > PIPELINE_JS_CODE_LIMIT {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' file '{rel_path}' exceeds 256 KiB"),
        ));
    }
    let code = String::from_utf8(bytes).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' file '{rel_path}' is not valid UTF-8"),
        )
    })?;
    if code.trim().is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step '{step_id}' file '{rel_path}' is empty"),
        ));
    }
    Ok(code)
}

fn take_sequence_or_empty(
    mapping: &mut serde_yaml::Mapping,
    key: &serde_yaml::Value,
    field_name: &str,
    op_name: &str,
) -> Result<Vec<serde_yaml::Value>, AppError> {
    match mapping.remove(key) {
        None | Some(serde_yaml::Value::Null) => Ok(Vec::new()),
        Some(serde_yaml::Value::Sequence(items)) => Ok(items),
        Some(_) => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("{op_name} on '{field_name}' requires a sequence target"),
        )),
    }
}

fn merge_values(
    existing: serde_yaml::Value,
    incoming: &serde_yaml::Value,
    key: &str,
) -> Result<serde_yaml::Value, AppError> {
    match (existing, incoming) {
        (serde_yaml::Value::Mapping(mut base), serde_yaml::Value::Mapping(patch)) => {
            for (patch_key, patch_value) in patch {
                match base.remove(patch_key) {
                    Some(old) => {
                        let merged = merge_values(old, patch_value, key)?;
                        base.insert(patch_key.clone(), merged);
                    }
                    None => {
                        base.insert(patch_key.clone(), patch_value.clone());
                    }
                }
            }
            Ok(serde_yaml::Value::Mapping(base))
        }
        (serde_yaml::Value::Sequence(mut base), serde_yaml::Value::Sequence(patch)) => {
            let mut positions = None;
            for item in patch {
                let Some(name) = item.get("name").and_then(serde_yaml::Value::as_str) else {
                    base.push(item.clone());
                    continue;
                };
                // Only index sequences with named patches. Keep the first base
                // match and include new names for subsequent patches.
                let by_name = positions.get_or_insert_with(|| {
                    let mut by_name = HashMap::new();
                    for (index, candidate) in base.iter().enumerate() {
                        if let Some(name) =
                            candidate.get("name").and_then(serde_yaml::Value::as_str)
                        {
                            by_name.entry(name.to_owned()).or_insert(index);
                        }
                    }
                    by_name
                });
                if let Some(&index) = by_name.get(name) {
                    let original = std::mem::take(&mut base[index]);
                    base[index] = merge_values(original, item, key)?;
                } else {
                    by_name.insert(name.to_owned(), base.len());
                    base.push(item.clone());
                }
            }
            Ok(serde_yaml::Value::Sequence(base))
        }
        (existing, incoming)
            if !matches!(
                existing,
                serde_yaml::Value::Mapping(_) | serde_yaml::Value::Sequence(_)
            ) && !matches!(
                incoming,
                serde_yaml::Value::Mapping(_) | serde_yaml::Value::Sequence(_)
            ) =>
        {
            Ok(incoming.clone())
        }
        (existing, incoming) => Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "raw-yaml key '{key}' type conflict: cannot merge {} into {}",
                yaml_kind(incoming),
                yaml_kind(&existing),
            ),
        )),
    }
}

fn yaml_kind(value: &serde_yaml::Value) -> &'static str {
    match value {
        serde_yaml::Value::Null => "null",
        serde_yaml::Value::Bool(_) => "boolean",
        serde_yaml::Value::Number(_) => "number",
        serde_yaml::Value::String(_) => "string",
        serde_yaml::Value::Sequence(_) => "sequence",
        serde_yaml::Value::Mapping(_) => "mapping",
        serde_yaml::Value::Tagged(_) => "tagged",
    }
}

// ============================================================================
// Bounded Regex Compilation (`regex` crate)
// ============================================================================

pub(crate) fn compile_regex(
    pattern: &str,
    case_insensitive: bool,
) -> Result<regex::Regex, AppError> {
    if pattern.len() > MAX_REGEX_PATTERN_LEN {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid regex: pattern exceeds {MAX_REGEX_PATTERN_LEN} bytes"),
        ));
    }
    regex::RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .size_limit(MAX_REGEX_SIZE_LIMIT)
        .dfa_size_limit(MAX_REGEX_DFA_SIZE_LIMIT)
        .nest_limit(MAX_REGEX_NEST_LIMIT)
        .build()
        .map_err(|error| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid regex: {error}"),
            )
        })
}

pub(super) fn validate_regex(pattern: &str) -> Result<(), AppError> {
    compile_regex(pattern, false).map(|_| ())
}
