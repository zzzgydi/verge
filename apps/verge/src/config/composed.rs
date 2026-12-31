use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, Read},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::config::{
    DataPaths, FileProfileStore, NodeStore, Profile, ProfileSource, UpdatePolicy,
    pipeline::is_reserved_proxy_name,
};
use crate::domain::{AppError, ErrorCode, ProfileId};

pub use crate::domain::{
    ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRoute, ComposedRouting,
};

pub const COMPOSED_RECIPE_VERSION: u32 = 1;
const MAX_COMPOSED_RECIPE_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_GROUP_URL: &str = "https://www.gstatic.com/generate_204";
const DEFAULT_GROUP_INTERVAL: u64 = 300;
const DEFAULT_SELECT_GROUP: &str = "Proxy";

/// Top-level Mihomo keys exclusively managed by the Composed Profile generator.
/// `verge-merge` must never override these keys.
pub const RESERVED_COMPOSED_MERGE_KEYS: [&str; 4] =
    ["proxies", "proxy-groups", "rules", "rule-providers"];

fn is_blank_or_comment_only_yaml(text: &str) -> bool {
    text.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    })
}

fn reject_yaml_merge_keys_in_json(value: &serde_json::Value, path: &str) -> Result<(), AppError> {
    match value {
        serde_json::Value::Object(map) => {
            for (raw_key, child) in map {
                let trimmed = raw_key.trim();
                if trimmed == "<<" {
                    let loc = if path.is_empty() {
                        "verge-merge".to_owned()
                    } else {
                        format!("verge-merge.{path}")
                    };
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "{loc} cannot contain YAML merge key '<<' (explicit literal keys are required)"
                        ),
                    ));
                }
                let next_path = if path.is_empty() {
                    trimmed.to_owned()
                } else {
                    format!("{path}.{trimmed}")
                };
                reject_yaml_merge_keys_in_json(child, &next_path)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let next_path = if path.is_empty() {
                    format!("[{idx}]")
                } else {
                    format!("{path}[{idx}]")
                };
                reject_yaml_merge_keys_in_json(item, &next_path)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_yaml_value_for_verge_merge(
    value: &Value,
    path: &str,
    is_root: bool,
) -> Result<(), AppError> {
    match value {
        Value::Mapping(map) => {
            let mut seen_root_lower = if is_root {
                Some(HashSet::with_capacity(map.len()))
            } else {
                None
            };
            for (raw_key, child) in map {
                let Some(key_str) = raw_key.as_str() else {
                    let loc = if path.is_empty() {
                        "verge-merge".to_owned()
                    } else {
                        format!("verge-merge.{path}")
                    };
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("{loc} mapping keys must be strings"),
                    ));
                };
                let trimmed = key_str.trim();
                if trimmed == "<<" {
                    let loc = if path.is_empty() {
                        "verge-merge".to_owned()
                    } else {
                        format!("verge-merge.{path}")
                    };
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "{loc} cannot contain YAML merge key '<<' (explicit literal keys are required)"
                        ),
                    ));
                }
                if is_root {
                    if trimmed.is_empty() {
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            "verge-merge contains an empty top-level key",
                        ));
                    }
                    let lower = trimmed.to_ascii_lowercase();
                    if RESERVED_COMPOSED_MERGE_KEYS.contains(&lower.as_str()) {
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            format!(
                                "verge-merge cannot override reserved composer key '{trimmed}' (proxies, proxy-groups, rules, and rule-providers are managed by the recipe)"
                            ),
                        ));
                    }
                    if let Some(seen) = seen_root_lower.as_mut()
                        && !seen.insert(lower)
                    {
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            format!("verge-merge contains duplicate top-level key '{trimmed}'"),
                        ));
                    }
                }
                let next_path = if path.is_empty() {
                    trimmed.to_owned()
                } else {
                    format!("{path}.{trimmed}")
                };
                validate_yaml_value_for_verge_merge(child, &next_path, false)?;
            }
            Ok(())
        }
        Value::Sequence(items) => {
            for (idx, item) in items.iter().enumerate() {
                let next_path = if path.is_empty() {
                    format!("[{idx}]")
                } else {
                    format!("{path}[{idx}]")
                };
                validate_yaml_value_for_verge_merge(item, &next_path, false)?;
            }
            Ok(())
        }
        Value::Number(num) => {
            if num.is_nan() || num.is_infinite() {
                let loc = if path.is_empty() {
                    "verge-merge".to_owned()
                } else {
                    format!("verge-merge.{path}")
                };
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("{loc} contains a non-finite number (NaN/inf is not supported)"),
                ));
            }
            Ok(())
        }
        Value::Tagged(tagged) => {
            let loc = if path.is_empty() {
                "verge-merge".to_owned()
            } else {
                format!("verge-merge.{path}")
            };
            Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("{loc} contains unsupported YAML tag '{}'", tagged.tag),
            ))
        }
        Value::Null | Value::Bool(_) | Value::String(_) => Ok(()),
    }
}

/// Validate a `verge-merge` top-level override map for general (user or agent) use:
/// rejects empty keys, duplicate normalized keys, YAML merge keys (`<<`) at root or
/// nested mappings, and the 4 keys exclusively managed by the Composed Profile generator
/// (`proxies`, `proxy-groups`, `rules`, `rule-providers`).
pub fn validate_composed_verge_merge(
    merge: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), AppError> {
    let mut seen_lower = HashSet::with_capacity(merge.len());
    for (raw_key, val) in merge {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "verge-merge contains an empty top-level key",
            ));
        }
        if trimmed == "<<" {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "verge-merge cannot contain YAML merge key '<<' (explicit literal keys are required)",
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        if RESERVED_COMPOSED_MERGE_KEYS.contains(&lower.as_str()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "verge-merge cannot override reserved composer key '{trimmed}' (proxies, proxy-groups, rules, and rule-providers are managed by the recipe)"
                ),
            ));
        }
        if !seen_lower.insert(lower) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("verge-merge contains duplicate top-level key '{trimmed}'"),
            ));
        }
        reject_yaml_merge_keys_in_json(val, trimmed)?;
    }
    Ok(())
}

/// Parse raw YAML text from the UI/editor into a validated optional `verge-merge` map.
/// Only blank or comment-only text resolves to `Ok(None)`; explicit `null`, non-mapping
/// documents, non-string mapping keys, YAML merge keys (`<<`), YAML tags, non-finite
/// floats (`NaN`/`inf`), duplicate normalized root keys, or reserved composer keys
/// return `ErrorCode::InvalidInput`.
pub fn parse_composed_verge_merge_yaml(
    raw: &str,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if is_blank_or_comment_only_yaml(cleaned) {
        return Ok(None);
    }
    let yaml_value: Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("invalid verge-merge YAML: {error}"),
        )
    })?;
    if !yaml_value.is_mapping() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "verge-merge must be a YAML mapping of top-level keys",
        ));
    }
    validate_yaml_value_for_verge_merge(&yaml_value, "", true)?;
    let json_value = serde_json::to_value(&yaml_value).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("verge-merge must use string keys and valid scalar/list/map values: {error}"),
        )
    })?;
    let serde_json::Value::Object(map) = json_value else {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "verge-merge must be a YAML mapping of top-level keys",
        ));
    };
    if map.is_empty() {
        return Ok(None);
    }
    validate_composed_verge_merge(&map)?;
    Ok(Some(map))
}

fn is_agent_allowed_composed_merge_key(lower_key: &str) -> bool {
    !RESERVED_COMPOSED_MERGE_KEYS.contains(&lower_key)
        && super::AGENT_ALLOWED_PIPELINE_KEYS.contains(&lower_key)
        && !super::RESERVED_PIPELINE_KEYS.contains(&lower_key)
        && !super::DANGEROUS_AGENT_INBOUND_CONTROL_KEYS.contains(&lower_key)
        && !super::PROTECTED_AGENT_NETWORK_KEYS.contains(&lower_key)
}

fn is_protected_existing_source_key(lower_key: &str) -> bool {
    super::RESERVED_PIPELINE_KEYS.contains(&lower_key)
        || super::DANGEROUS_AGENT_INBOUND_CONTROL_KEYS.contains(&lower_key)
        || super::PROTECTED_AGENT_NETWORK_KEYS.contains(&lower_key)
        || matches!(
            lower_key,
            "tunnels" | "external-controller-cors" | "iptables"
        )
}

fn collect_restricted_composed_merge_entries(
    recipe: &ComposedRecipe,
) -> BTreeMap<String, (String, serde_json::Value)> {
    let mut restricted = BTreeMap::new();
    let Some(merge) = recipe.verge_merge.as_ref() else {
        return restricted;
    };
    for (raw_key, val) in merge {
        let trimmed = raw_key.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !is_agent_allowed_composed_merge_key(&lower) {
            restricted.insert(lower, (trimmed.to_owned(), val.clone()));
        }
    }
    restricted
}

fn first_differing_composed_merge_key(
    current: &BTreeMap<String, (String, serde_json::Value)>,
    next: &BTreeMap<String, (String, serde_json::Value)>,
) -> Option<String> {
    for (lower, (display, next_val)) in next {
        match current.get(lower) {
            Some((_, cur_val)) if cur_val == next_val => {}
            _ => return Some(display.clone()),
        }
    }
    for (lower, (display, _)) in current {
        if !next.contains_key(lower) {
            return Some(display.clone());
        }
    }
    None
}

/// Enforce Agent/MCP security policy on `ComposedRecipe.verge_merge`:
/// runs reserved-key and YAML merge-key validation, restricts new/changed keys strictly
/// to the existing `AGENT_ALLOWED_PIPELINE_KEYS` allowlist (blocking `tunnels`, `dns`,
/// `tun`, `listeners`, `external-controller*`, `secret`, ports, `authentication`, `sniffer`,
/// etc.), and when overwriting an existing recipe, rejects any change or deletion of
/// desktop-configured protected/restricted `verge-merge` keys.
pub fn validate_agent_composed_recipe_update(
    existing: Option<&ComposedRecipe>,
    next: &ComposedRecipe,
) -> Result<(), AppError> {
    if let Some(merge) = next.verge_merge.as_ref() {
        validate_composed_verge_merge(merge)?;
    }
    let current_restricted = existing
        .map(collect_restricted_composed_merge_entries)
        .unwrap_or_default();
    let next_restricted = collect_restricted_composed_merge_entries(next);
    if current_restricted != next_restricted {
        let offending = first_differing_composed_merge_key(&current_restricted, &next_restricted)
            .unwrap_or_else(|| "verge-merge".to_owned());
        let detail = if existing.is_some()
            && current_restricted.contains_key(&offending.to_ascii_lowercase())
        {
            format!(
                "agent composed profile overwrite cannot modify or remove protected key '{offending}' in verge-merge"
            )
        } else {
            format!(
                "agent composed profile writes cannot set restricted key '{offending}' in verge-merge (allowed keys: mode, log-level, tcp-concurrent, unified-delay, find-process-mode, keep-alive-interval, keep-alive-idle, proxy-providers)"
            )
        };
        return Err(AppError::new(ErrorCode::PermissionDenied, detail));
    }
    Ok(())
}

/// Convenience wrapper for validating a brand-new Agent/MCP `ComposedRecipe` (no existing recipe).
pub fn validate_agent_composed_recipe(recipe: &ComposedRecipe) -> Result<(), AppError> {
    validate_agent_composed_recipe_update(None, recipe)
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComposedYamlOutput {
    pub yaml: String,
    pub node_count: usize,
    pub missing_node_ids: Vec<String>,
    pub warnings: Vec<String>,
}

fn yaml_key(key: &str) -> Value {
    Value::String(key.to_owned())
}

fn map_get_str<'a>(map: &'a Mapping, key: &str) -> Option<&'a str> {
    map.get(yaml_key(key)).and_then(Value::as_str)
}

fn push_warning(warnings: &mut Vec<String>, message: impl Into<String>) {
    let message = message.into();
    if !warnings.iter().any(|existing| existing == &message) {
        warnings.push(message);
    }
}

fn is_builtin_group_member(name: &str) -> bool {
    matches!(
        name,
        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE"
    )
}

fn strip_dialer_keys(map: &mut Mapping) {
    let keys: Vec<Value> = map
        .keys()
        .filter(|key| key.as_str().is_some_and(super::nodes::is_dialer_key))
        .cloned()
        .collect();
    for key in keys {
        map.remove(&key);
    }
}

fn serialize_composed_recipe(recipe: &ComposedRecipe) -> Result<String, AppError> {
    if recipe.version != COMPOSED_RECIPE_VERSION {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported composed recipe version {} (expected {COMPOSED_RECIPE_VERSION})",
                recipe.version
            ),
        ));
    }
    let yaml = serde_yaml::to_string(recipe).map_err(super::storage_error)?;
    if yaml.len() > MAX_COMPOSED_RECIPE_BYTES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "composed.yaml exceeds size limit",
        ));
    }
    Ok(yaml)
}

fn read_composed_recipe_file(path: &Path, id: &ProfileId) -> Result<String, AppError> {
    let file = fs::File::open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            AppError::new(
                ErrorCode::NotFound,
                format!(
                    "composed recipe file not found for profile '{}'",
                    id.as_str()
                ),
            )
        } else {
            super::storage_error(error)
        }
    })?;
    if file.metadata().map_err(super::storage_error)?.len() > MAX_COMPOSED_RECIPE_BYTES as u64 {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "composed recipe file for profile '{}' exceeds {} byte limit",
                id.as_str(),
                MAX_COMPOSED_RECIPE_BYTES
            ),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_COMPOSED_RECIPE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(super::storage_error)?;
    if bytes.len() > MAX_COMPOSED_RECIPE_BYTES {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "composed recipe file for profile '{}' exceeds {} byte limit",
                id.as_str(),
                MAX_COMPOSED_RECIPE_BYTES
            ),
        ));
    }
    String::from_utf8(bytes).map_err(super::storage_error)
}

struct CollectedProxy {
    node_id: String,
    name: String,
    dialer: Option<String>,
    mapping: Mapping,
}

struct ResolvedGroupSpec {
    name: String,
    group_type: String,
    proxies: Vec<String>,
    url: Option<String>,
    interval: Option<u64>,
}

fn resolve_group_specs(specs: &[ComposedGroupSpec]) -> Result<Vec<ResolvedGroupSpec>, AppError> {
    let mut group_names = HashSet::new();
    let mut resolved = Vec::with_capacity(specs.len());
    for spec in specs {
        let name = spec.name.trim().to_owned();
        if name.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "composed proxy group name must not be empty",
            ));
        }
        if is_reserved_proxy_name(&name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("composed proxy group name '{name}' is reserved by Mihomo"),
            ));
        }
        if !group_names.insert(name.clone()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate composed proxy group name '{name}'"),
            ));
        }
        let group_type = spec.group_type.trim().to_ascii_lowercase();
        if !matches!(
            group_type.as_str(),
            "select" | "url-test" | "fallback" | "load-balance"
        ) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "unsupported composed proxy group type '{}' for group '{name}'",
                    spec.group_type
                ),
            ));
        }
        if spec.interval == Some(0) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("composed proxy group '{name}' interval must be greater than zero"),
            ));
        }
        resolved.push(ResolvedGroupSpec {
            name,
            group_type,
            proxies: spec.proxies.clone(),
            url: spec.url.clone(),
            interval: spec.interval,
        });
    }
    Ok(resolved)
}

fn validate_dialers(
    collected: &[CollectedProxy],
    seen_proxies: &HashMap<String, String>,
    group_names: &HashSet<String>,
) -> Result<(), AppError> {
    let mut dialer_edges: BTreeMap<&str, &str> = BTreeMap::new();
    for proxy in collected {
        let Some(dialer) = proxy.dialer.as_deref() else {
            continue;
        };
        if is_reserved_proxy_name(dialer) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' (node '{}') has invalid dialer '{dialer}': reserved built-in names cannot be used as dialer-proxy",
                    proxy.name, proxy.node_id
                ),
            ));
        }
        if dialer == proxy.name {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' (node '{}') has self-referencing dialer '{dialer}'",
                    proxy.name, proxy.node_id
                ),
            ));
        }
        if group_names.contains(dialer) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' (node '{}') references dialer '{dialer}', which is a proxy group; dialer must reference a node alias in this recipe",
                    proxy.name, proxy.node_id
                ),
            ));
        }
        if !seen_proxies.contains_key(dialer) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' (node '{}') references missing dialer '{dialer}'",
                    proxy.name, proxy.node_id
                ),
            ));
        }
        dialer_edges.insert(proxy.name.as_str(), dialer);
    }

    let mut resolved: HashSet<&str> = HashSet::new();
    for &start in dialer_edges.keys() {
        if resolved.contains(start) {
            continue;
        }
        let mut path: Vec<&str> = Vec::new();
        let mut in_path: HashSet<&str> = HashSet::new();
        let mut cur = start;
        while let Some(&next) = dialer_edges.get(cur) {
            in_path.insert(cur);
            path.push(cur);
            if in_path.contains(next) {
                let pos = path.iter().position(|&node| node == next).unwrap_or(0);
                let mut cycle: Vec<&str> = path[pos..].to_vec();
                cycle.push(next);
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("dialer-proxy cycle detected: {}", cycle.join(" -> ")),
                ));
            }
            if resolved.contains(next) {
                break;
            }
            cur = next;
        }
        for node in path {
            resolved.insert(node);
        }
    }

    Ok(())
}

fn validate_group_graph_acyclic<'a>(
    edges: &BTreeMap<&'a str, Vec<&'a str>>,
) -> Result<(), AppError> {
    #[derive(Clone, Copy, Eq, PartialEq)]
    enum State {
        Visiting,
        Visited,
    }

    fn dfs<'a>(
        node: &'a str,
        edges: &BTreeMap<&'a str, Vec<&'a str>>,
        state: &mut HashMap<&'a str, State>,
        path: &mut Vec<&'a str>,
    ) -> Result<(), AppError> {
        state.insert(node, State::Visiting);
        path.push(node);
        if let Some(neighbors) = edges.get(node) {
            for &next in neighbors {
                match state.get(next).copied() {
                    Some(State::Visiting) => {
                        let pos = path.iter().position(|&item| item == next).unwrap_or(0);
                        let mut cycle: Vec<&str> = path[pos..].to_vec();
                        cycle.push(next);
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            format!("proxy group cycle detected: {}", cycle.join(" -> ")),
                        ));
                    }
                    Some(State::Visited) => {}
                    None => dfs(next, edges, state, path)?,
                }
            }
        }
        path.pop();
        state.insert(node, State::Visited);
        Ok(())
    }

    let mut state: HashMap<&str, State> = HashMap::new();
    let mut path: Vec<&str> = Vec::new();
    for &start in edges.keys() {
        if !state.contains_key(start) {
            dfs(start, edges, &mut state, &mut path)?;
        }
    }
    Ok(())
}

fn build_proxy_groups(
    specs: &[ResolvedGroupSpec],
    seen_proxies: &HashMap<String, String>,
    group_names: &HashSet<String>,
    missing_node_aliases: &HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Value>, AppError> {
    let mut group_edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut groups = Vec::with_capacity(specs.len());

    for spec in specs {
        let name = spec.name.as_str();
        let group_type = spec.group_type.as_str();

        let mut members: Vec<String> = Vec::new();
        let mut seen_members: HashSet<String> = HashSet::new();
        for raw_member in &spec.proxies {
            let member = raw_member.trim();
            if member.is_empty() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("proxy group '{name}' contains an empty member"),
                ));
            }
            if member == name {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("proxy group cycle detected: {name} -> {name}"),
                ));
            }
            if seen_proxies.contains_key(member) || is_builtin_group_member(member) {
                // Valid resolved node alias or Mihomo built-in policy name.
            } else if group_names.contains(member) {
                let target = group_names
                    .get(member)
                    .map(String::as_str)
                    .expect("group name presence checked above");
                let neighbors = group_edges.entry(name).or_default();
                if !neighbors.contains(&target) {
                    neighbors.push(target);
                }
            } else if missing_node_aliases.contains(member) {
                push_warning(
                    warnings,
                    format!("proxy group '{name}' skipped missing node '{member}'"),
                );
                continue;
            } else {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("proxy group '{name}' references unknown proxy or group '{member}'"),
                ));
            }

            if seen_members.insert(member.to_owned()) {
                members.push(member.to_owned());
            }
        }

        if members.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy group '{name}' has no matching proxies; composed profile generation aborted"
                ),
            ));
        }

        let mut group = Mapping::new();
        group.insert(yaml_key("name"), Value::String(name.to_owned()));
        group.insert(yaml_key("type"), Value::String(group_type.to_owned()));
        group.insert(
            yaml_key("proxies"),
            Value::Sequence(members.into_iter().map(Value::String).collect()),
        );
        if group_type != "select" || spec.url.is_some() {
            let url = spec
                .url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .unwrap_or(DEFAULT_GROUP_URL);
            group.insert(yaml_key("url"), Value::String(url.to_owned()));
        }
        if group_type != "select" || spec.interval.is_some() {
            let interval = spec.interval.unwrap_or(DEFAULT_GROUP_INTERVAL);
            group.insert(yaml_key("interval"), Value::Number(interval.into()));
        }
        groups.push(Value::Mapping(group));
    }

    validate_group_graph_acyclic(&group_edges)?;
    Ok(groups)
}

// Use the same generated fields when checking protected settings on MCP regeneration.
fn composed_overrides(recipe: &ComposedRecipe) -> Result<Mapping, AppError> {
    let mut fields = Mapping::new();
    if let Some(merge) = recipe.verge_merge.as_ref().filter(|map| !map.is_empty()) {
        for (raw_key, json_val) in merge {
            let trimmed = raw_key.trim();
            let yaml_val = serde_yaml::to_value(json_val).map_err(|error| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("invalid verge-merge value for key '{trimmed}': {error}"),
                )
            })?;
            let target_key = if trimmed.eq_ignore_ascii_case("mode") {
                yaml_key("mode")
            } else {
                yaml_key(trimmed)
            };
            fields.insert(target_key, yaml_val);
        }
    }
    // A fresh installation has no saved network override yet. Respect explicit
    // listeners (including a zero port) and leave the final network layer in charge.
    if ![
        "mixed-port",
        "port",
        "socks-port",
        "redir-port",
        "tproxy-port",
        "listeners",
    ]
    .iter()
    .any(|key| fields.contains_key(*key))
    {
        let port = crate::domain::CoreNetworkSettings::default().mixed_port;
        fields.insert(yaml_key("mixed-port"), Value::Number(port.into()));
    }
    Ok(fields)
}

pub fn compose_profile_yaml(
    recipe: &ComposedRecipe,
    _nodes: &NodeStore,
    store: &FileProfileStore,
) -> Result<ComposedYamlOutput, AppError> {
    if recipe.version != COMPOSED_RECIPE_VERSION {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported composed recipe version {} (expected {COMPOSED_RECIPE_VERSION})",
                recipe.version
            ),
        ));
    }
    if let Some(merge) = recipe.verge_merge.as_ref() {
        validate_composed_verge_merge(merge)?;
    }

    let explicit_groups = if recipe.groups.is_empty() {
        None
    } else {
        Some(resolve_group_specs(&recipe.groups)?)
    };

    let needed_ids = recipe
        .nodes
        .iter()
        .map(|node| node.node_id.trim())
        .collect();
    let pool_proxies = store.pool_proxies_for_ids(Some(&needed_ids))?;
    let mut warnings = Vec::new();
    let mut missing_node_ids = Vec::new();
    let mut missing_node_aliases = HashSet::new();
    let mut seen_proxies: HashMap<String, String> = HashMap::new();
    let mut collected = Vec::new();

    for item in &recipe.nodes {
        let node_id = item.node_id.trim();
        if node_id.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "composed node entry has empty node_id",
            ));
        }
        let Some(base_mapping) = pool_proxies.get(node_id) else {
            if !missing_node_ids.iter().any(|existing| existing == node_id) {
                missing_node_ids.push(node_id.to_owned());
            }
            if let Some(alias) = item
                .alias
                .as_deref()
                .map(str::trim)
                .filter(|alias| !alias.is_empty())
            {
                missing_node_aliases.insert(alias.to_owned());
            }
            push_warning(
                &mut warnings,
                format!("node '{node_id}' was not found in the node pool; skipped"),
            );
            continue;
        };

        let mut copied = base_mapping.clone();
        let proxy_name = item
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                map_get_str(&copied, "name")
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            });
        let Some(proxy_name) = proxy_name else {
            push_warning(
                &mut warnings,
                format!("node '{node_id}' has no usable name; skipped"),
            );
            continue;
        };

        if is_reserved_proxy_name(&proxy_name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy name '{proxy_name}' from node '{node_id}' conflicts with a reserved name"
                ),
            ));
        }
        if let Some(existing_id) = seen_proxies.get(&proxy_name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "duplicate proxy name '{proxy_name}': already defined by node '{existing_id}', conflicts with node '{node_id}'"
                ),
            ));
        }

        // Always strip inherited `dialer-proxy` / `dialer_proxy` keys so a node without
        // an explicit recipe dialer can never misbind to a proxy from another source.
        strip_dialer_keys(&mut copied);
        let dialer = item
            .dialer
            .as_deref()
            .map(str::trim)
            .filter(|dialer| !dialer.is_empty())
            .map(str::to_owned);
        if let Some(dialer_name) = &dialer {
            copied.insert(yaml_key("dialer-proxy"), Value::String(dialer_name.clone()));
        }

        copied.insert(yaml_key("name"), Value::String(proxy_name.clone()));
        seen_proxies.insert(proxy_name.clone(), node_id.to_owned());
        collected.push(CollectedProxy {
            node_id: node_id.to_owned(),
            name: proxy_name,
            dialer,
            mapping: copied,
        });
    }

    // A chain with a missing relay is unavailable as a whole. Keep the recipe intact.
    if !missing_node_aliases.is_empty() {
        let mut children = HashMap::<&str, Vec<&str>>::new();
        for proxy in &collected {
            if missing_node_aliases.contains(&proxy.name) {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!("duplicate proxy alias '{}'", proxy.name),
                ));
            }
            if let Some(dialer) = proxy.dialer.as_deref() {
                children.entry(dialer).or_default().push(&proxy.name);
            }
        }
        let mut pending: Vec<_> = missing_node_aliases.iter().cloned().collect();
        while let Some(alias) = pending.pop() {
            if let Some(dependents) = children.remove(alias.as_str()) {
                for dependent in dependents {
                    warnings.push(format!(
                        "Skipped '{dependent}' because its relay '{alias}' is unavailable"
                    ));
                    missing_node_aliases.insert(dependent.to_owned());
                    pending.push(dependent.to_owned());
                    seen_proxies.remove(dependent);
                }
            }
        }
        collected.retain(|proxy| !missing_node_aliases.contains(&proxy.name));
    }

    if collected.is_empty() {
        let detail = if !missing_node_ids.is_empty() {
            format!(
                "composed profile resolved 0 proxies (missing nodes: {})",
                missing_node_ids.join(", ")
            )
        } else if !warnings.is_empty() {
            format!(
                "composed profile resolved 0 proxies ({})",
                warnings.join("; ")
            )
        } else {
            "composed profile must contain at least one valid proxy".to_owned()
        };
        return Err(AppError::new(ErrorCode::InvalidInput, detail));
    }

    let resolved_groups = match explicit_groups {
        Some(groups) => groups,
        None => vec![ResolvedGroupSpec {
            name: DEFAULT_SELECT_GROUP.to_owned(),
            group_type: "select".to_owned(),
            proxies: collected.iter().map(|proxy| proxy.name.clone()).collect(),
            url: None,
            interval: None,
        }],
    };

    let group_names: HashSet<String> = resolved_groups
        .iter()
        .map(|group| group.name.clone())
        .collect();
    for proxy in &collected {
        if group_names.contains(&proxy.name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy name '{}' from node '{}' conflicts with proxy group '{}'",
                    proxy.name, proxy.node_id, proxy.name
                ),
            ));
        }
    }

    validate_dialers(&collected, &seen_proxies, &group_names)?;
    let groups = build_proxy_groups(
        &resolved_groups,
        &seen_proxies,
        &group_names,
        &missing_node_aliases,
        &mut warnings,
    )?;

    let node_count = collected.len();
    let proxies: Vec<Value> = collected
        .into_iter()
        .map(|proxy| Value::Mapping(proxy.mapping))
        .collect();

    let mut root = Mapping::new();
    root.insert(yaml_key("mode"), Value::String("rule".to_owned()));
    root.insert(yaml_key("proxies"), Value::Sequence(proxies));
    root.insert(yaml_key("proxy-groups"), Value::Sequence(groups));

    let mut routing = recipe.routing.clone();
    if routing.fallback.trim().is_empty() {
        routing.fallback = DEFAULT_SELECT_GROUP.to_owned();
    }
    let paths = store.paths();
    crate::config::rulesets::apply_routing(&mut root, &routing, &paths)?;

    debug_assert!(!root.contains_key(yaml_key("dns")));
    root.extend(composed_overrides(recipe)?);
    let yaml = serde_yaml::to_string(&Value::Mapping(root))
        .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;

    Ok(ComposedYamlOutput {
        yaml,
        node_count,
        missing_node_ids,
        warnings,
    })
}

/// Complete pre-mutation snapshot for transactional rollback of an active
/// Composed profile overwrite or regenerate (including `composed.yaml` and
/// `runtime/runtime-config.yaml`).
#[derive(Clone, Debug)]
pub struct ComposedProfileSnapshot {
    pub profile: Profile,
    pub recipe_bytes: Option<Vec<u8>>,
    pub source_bytes: Option<Vec<u8>>,
    pub lock_bytes: Option<Vec<u8>>,
    pub previous_bytes: Option<Vec<u8>>,
    pub runtime_bytes: Option<Vec<u8>>,
}

impl FileProfileStore {
    /// Enforce Agent/MCP composed profile write policy against the store:
    /// checks target profile type, enforces `AGENT_ALLOWED_PIPELINE_KEYS` on new/changed
    /// `verge-merge` keys, rejects `<<` and reserved composer keys, and refuses any overwrite
    /// that would alter or delete desktop-configured protected keys in `composed.yaml` or
    /// `source.yaml` (e.g. `dns`, `authentication`, `tunnels`, `tun`, `listeners`, ports).
    pub fn validate_agent_composed_profile_write(
        &self,
        target_id: Option<&ProfileId>,
        recipe: &ComposedRecipe,
    ) -> Result<(), AppError> {
        let Some(id) = target_id else {
            return validate_agent_composed_recipe_update(None, recipe);
        };
        let Some(existing_profile) = self.manifest.profiles.iter().find(|p| &p.id == id) else {
            return validate_agent_composed_recipe_update(None, recipe);
        };
        if !existing_profile.is_composed() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "profile already exists and is not composed",
            ));
        }
        let existing_recipe = self.composed_recipe(id)?;
        validate_agent_composed_recipe_update(Some(&existing_recipe), recipe)?;

        // Also guard against overwriting, removing, or re-introducing protected/dangerous
        // keys relative to the existing profile's source.yaml (fail-closed if unreadable).
        let existing_source = self.yaml(id)?;
        let parsed_existing = super::parse_yaml_mapping(&existing_source)?;
        let existing_map = parsed_existing.as_mapping().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("existing source.yaml for profile '{}' is not a YAML mapping", existing_profile.name),
            )
        })?;
        let existing_by_lower: HashMap<String, (&str, &serde_yaml::Value)> = existing_map
            .iter()
            .filter_map(|(raw_key, val)| {
                let key_str = raw_key.as_str()?.trim();
                Some((key_str.to_ascii_lowercase(), (key_str, val)))
            })
            .collect();
        let generated = composed_overrides(recipe)?;
        let next_merge_by_lower: HashMap<String, (&str, &Value)> = generated
            .iter()
            .filter_map(|(key, value)| {
                let key = key.as_str()?;
                Some((key.to_ascii_lowercase(), (key, value)))
            })
            .collect();
        for (lower, (key_str, existing_val)) in &existing_by_lower {
            if !is_protected_existing_source_key(lower) {
                continue;
            }
            if next_merge_by_lower.get(lower).map(|(_, v)| *v) != Some(*existing_val) {
                return Err(AppError::new(
                    ErrorCode::PermissionDenied,
                    format!(
                        "agent composed profile overwrite would alter or remove protected network setting '{}' on profile '{}'",
                        key_str, existing_profile.name
                    ),
                ));
            }
        }
        for (lower, (key_str, _)) in &next_merge_by_lower {
            if !is_protected_existing_source_key(lower) {
                continue;
            }
            if !existing_by_lower.contains_key(lower) {
                return Err(AppError::new(
                    ErrorCode::PermissionDenied,
                    format!(
                        "agent composed profile overwrite would re-introduce protected network setting '{}' removed from source.yaml on profile '{}'",
                        key_str, existing_profile.name
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn composed_recipe(&self, id: &ProfileId) -> Result<ComposedRecipe, AppError> {
        let index = self.profile_index(id)?;
        if !self.manifest.profiles[index].is_composed() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile is not composed",
            ));
        }
        let path = self.paths().profile_composed_file(id.as_str());
        let raw = read_composed_recipe_file(&path, id)?;
        let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
        let recipe: ComposedRecipe = serde_yaml::from_str(cleaned).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "invalid composed.yaml for profile '{}': {error}",
                    id.as_str()
                ),
            )
        })?;
        if recipe.version != COMPOSED_RECIPE_VERSION {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "unsupported composed.yaml version {} for profile '{}' (expected {COMPOSED_RECIPE_VERSION})",
                    recipe.version,
                    id.as_str()
                ),
            ));
        }
        Ok(recipe)
    }

    pub fn snapshot_composed_profile(
        &self,
        id: &ProfileId,
    ) -> Result<ComposedProfileSnapshot, AppError> {
        use super::read_optional_bytes;
        let paths = self.paths();
        Ok(ComposedProfileSnapshot {
            profile: self.manifest.profiles[self.profile_index(id)?].clone(),
            recipe_bytes: read_optional_bytes(&paths.profile_composed_file(id.as_str()))?,
            source_bytes: read_optional_bytes(&self.profile_path(id))?,
            lock_bytes: read_optional_bytes(&paths.profile_lock_file(id.as_str()))?,
            previous_bytes: read_optional_bytes(&self.snapshot_path(id))?,
            runtime_bytes: self.snapshot_runtime_artifact()?,
        })
    }

    pub fn restore_composed_profile_snapshot(
        &mut self,
        snapshot: &ComposedProfileSnapshot,
    ) -> Result<(), AppError> {
        use super::restore_optional_bytes;
        let id = &snapshot.profile.id;
        let index = self.profile_index(id)?;
        let paths = self.paths();
        self.manifest.profiles[index] = snapshot.profile.clone();

        // Attempt all restores (recipe, source, lock, previous, runtime, manifest),
        // retaining the first failure.
        let mut first_error: Option<AppError> = None;
        let mut record = |res: Result<(), AppError>| {
            if let Err(err) = res
                && first_error.is_none()
            {
                first_error = Some(err);
            }
        };
        record(restore_optional_bytes(
            &paths.profile_composed_file(id.as_str()),
            snapshot.recipe_bytes.as_deref(),
        ));
        record(restore_optional_bytes(
            &self.profile_path(id),
            snapshot.source_bytes.as_deref(),
        ));
        record(restore_optional_bytes(
            &paths.profile_lock_file(id.as_str()),
            snapshot.lock_bytes.as_deref(),
        ));
        record(restore_optional_bytes(
            &self.snapshot_path(id),
            snapshot.previous_bytes.as_deref(),
        ));
        record(
            self.restore_runtime_snapshot(snapshot.runtime_bytes.as_deref())
                .map(|_| ()),
        );
        record(self.save_manifest());
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn commit_composed_profile_update(
        &mut self,
        id: &ProfileId,
        recipe_yaml: &str,
        source_yaml: &str,
        now: i64,
        mutate_profile: impl FnOnce(&mut Profile),
    ) -> Result<usize, AppError> {
        let paths = self.paths();
        let profile_dir = paths.profile_dir(id.as_str());
        let composed_path = paths.profile_composed_file(id.as_str());
        let old_recipe_bytes = super::read_optional_bytes(&composed_path)?;

        DataPaths::ensure_private_dir(&profile_dir).map_err(super::storage_error)?;
        super::atomic_write_private(&composed_path, recipe_yaml.as_bytes())
            .map_err(super::storage_error)?;

        match self.commit_profile_source_update(id, source_yaml, now, true, mutate_profile) {
            Ok(updated_index) => Ok(updated_index),
            Err(mut error) => {
                if let Err(failure) =
                    super::restore_optional_bytes(&composed_path, old_recipe_bytes.as_deref())
                {
                    error.message.push_str(&format!(
                        " (failed to restore {}: {})",
                        composed_path.display(),
                        failure.message
                    ));
                }
                Err(error)
            }
        }
    }

    pub fn compose_profile(
        &mut self,
        id: ProfileId,
        name: String,
        recipe: ComposedRecipe,
        now: i64,
    ) -> Result<(Profile, ComposedYamlOutput), AppError> {
        if name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile name is empty",
            ));
        }
        let output = compose_profile_yaml(&recipe, &self.nodes, self)?;
        self.persist_composed_profile(id, name, recipe, output, now)
    }

    pub(crate) fn persist_composed_profile(
        &mut self,
        id: ProfileId,
        name: String,
        recipe: ComposedRecipe,
        output: ComposedYamlOutput,
        now: i64,
    ) -> Result<(Profile, ComposedYamlOutput), AppError> {
        if name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile name is empty",
            ));
        }
        let recipe_yaml = serialize_composed_recipe(&recipe)?;

        let existing_index = self.profile_index(&id).ok();
        let Some(index) = existing_index else {
            let profile = Profile::new(
                id.clone(),
                name,
                ProfileSource::Composed,
                UpdatePolicy::Manual,
                now,
                None,
            )?;
            self.import(profile.clone(), &output.yaml)?;
            let composed_path = self.paths().profile_composed_file(id.as_str());
            if let Err(mut error) =
                super::atomic_write_private(&composed_path, recipe_yaml.as_bytes())
                    .map_err(super::storage_error)
            {
                if let Err(rollback_err) = self.delete(&id) {
                    error.message.push_str(&format!(
                        " (failed to roll back new composed profile '{}': {})",
                        id.as_str(),
                        rollback_err.message
                    ));
                }
                return Err(error);
            }
            return Ok((profile, output));
        };

        if !self.manifest.profiles[index].is_composed() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "profile already exists and is not composed",
            ));
        }
        let updated_index =
            self.commit_composed_profile_update(&id, &recipe_yaml, &output.yaml, now, |updated| {
                updated.name = name;
                updated.source = ProfileSource::Composed;
                updated.updated_at = now;
                updated.next_update_at = None;
                updated.consecutive_failures = 0;
                updated.last_error = None;
                updated.user_agent = None;
            })?;
        Ok((self.manifest.profiles[updated_index].clone(), output))
    }

    pub fn regenerate_composed_profile(
        &mut self,
        id: &ProfileId,
        now: i64,
    ) -> Result<ComposedYamlOutput, AppError> {
        let recipe = self.composed_recipe(id)?;
        let output = compose_profile_yaml(&recipe, &self.nodes, self)?;
        self.persist_regenerated_composed_profile(id, recipe, output, now)
    }

    pub(crate) fn persist_regenerated_composed_profile(
        &mut self,
        id: &ProfileId,
        recipe: ComposedRecipe,
        output: ComposedYamlOutput,
        now: i64,
    ) -> Result<ComposedYamlOutput, AppError> {
        let index = self.profile_index(id)?;
        if !self.manifest.profiles[index].is_composed() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile is not composed and cannot be regenerated",
            ));
        }
        let recipe_yaml = serialize_composed_recipe(&recipe)?;
        self.commit_composed_profile_update(id, &recipe_yaml, &output.yaml, now, |updated| {
            updated.source = ProfileSource::Composed;
            updated.updated_at = now;
            updated.next_update_at = None;
            updated.consecutive_failures = 0;
            updated.last_error = None;
        })?;
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use crate::config::UpsertManualNodeInput;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path =
                std::env::temp_dir().join(format!("verge-composed-{label}-{}", hex::encode(nonce)));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store(label: &str) -> (TestDir, FileProfileStore) {
        let dir = TestDir::new(label);
        let store = FileProfileStore::open(&dir.0).unwrap();
        (dir, store)
    }

    fn add_manual(
        store: &mut FileProfileStore,
        name: &str,
        port: u16,
    ) -> crate::config::ManualNodeRecord {
        let proxy = serde_yaml::from_str::<Value>(&format!(
            "type: socks5\nserver: 198.51.100.10\nport: {port}\nusername: user\npassword: secret\n"
        ))
        .unwrap();
        store
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some(name.to_owned()),
                    hidden: None,
                    tags: None,
                    proxy,
                },
                None,
                100,
            )
            .unwrap()
    }

    fn add_manual_with_yaml(
        store: &mut FileProfileStore,
        name: &str,
        yaml: &str,
    ) -> crate::config::ManualNodeRecord {
        let proxy = serde_yaml::from_str::<Value>(yaml).unwrap();
        store
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some(name.to_owned()),
                    hidden: None,
                    tags: None,
                    proxy,
                },
                None,
                100,
            )
            .unwrap()
    }

    fn import_source(store: &mut FileProfileStore, id: &str, yaml: &str) {
        let pid = ProfileId::parse(id).unwrap();
        store
            .import(
                Profile::new(
                    pid,
                    format!("Source {id}"),
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                yaml,
            )
            .unwrap();
    }

    fn pool_id_by_name(store: &FileProfileStore, name: &str) -> String {
        let pool = store.pool_proxies().unwrap();
        let matches: Vec<String> = pool
            .into_iter()
            .filter_map(|(id, map)| (map_get_str(&map, "name") == Some(name)).then_some(id))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one pool proxy named '{name}', found {matches:?}"
        );
        matches.into_iter().next().unwrap()
    }

    fn pool_id_by_name_and_server(store: &FileProfileStore, name: &str, server: &str) -> String {
        let pool = store.pool_proxies().unwrap();
        let matches: Vec<String> = pool
            .into_iter()
            .filter_map(|(id, map)| {
                (map_get_str(&map, "name") == Some(name)
                    && map_get_str(&map, "server") == Some(server))
                .then_some(id)
            })
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one pool proxy named '{name}' at '{server}', found {matches:?}"
        );
        matches.into_iter().next().unwrap()
    }

    fn node(node_id: impl Into<String>, alias: Option<&str>, dialer: Option<&str>) -> ComposedNode {
        ComposedNode {
            node_id: node_id.into(),
            alias: alias.map(str::to_owned),
            dialer: dialer.map(str::to_owned),
        }
    }

    fn group(
        name: &str,
        group_type: &str,
        proxies: &[&str],
        url: Option<&str>,
        interval: Option<u64>,
    ) -> ComposedGroupSpec {
        ComposedGroupSpec {
            name: name.to_owned(),
            group_type: group_type.to_owned(),
            proxies: proxies.iter().map(|&p| p.to_owned()).collect(),
            url: url.map(str::to_owned),
            interval,
        }
    }

    fn recipe(
        nodes: Vec<ComposedNode>,
        groups: Vec<ComposedGroupSpec>,
        fallback: &str,
    ) -> ComposedRecipe {
        ComposedRecipe {
            version: COMPOSED_RECIPE_VERSION,
            nodes,
            groups,
            routing: ComposedRouting {
                download_proxy: None,
                rules: Vec::new(),
                fallback: fallback.to_owned(),
            },
            verge_merge: None,
        }
    }

    fn parsed_composed(yaml: &str) -> Value {
        serde_yaml::from_str(yaml).unwrap()
    }

    fn proxy_names(value: &Value) -> Vec<String> {
        value
            .get("proxies")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|item| item.get("name").and_then(Value::as_str).unwrap().to_owned())
            .collect()
    }

    fn group_names(value: &Value) -> Vec<String> {
        value
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|item| item.get("name").and_then(Value::as_str).unwrap().to_owned())
            .collect()
    }

    fn proxy_by_name<'a>(value: &'a Value, name: &str) -> &'a Mapping {
        value
            .get("proxies")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .filter_map(Value::as_mapping)
            .find(|map| map_get_str(map, "name") == Some(name))
            .unwrap()
    }

    #[test]
    fn numeric_looking_ids_round_trip_as_yaml_strings() {
        for id in ["33448e13", "12345678", "00123456"] {
            let original = recipe(vec![node(id, Some("Exit"), None)], Vec::new(), "Proxy");
            let raw = serialize_composed_recipe(&original).unwrap();
            assert_eq!(
                serde_yaml::from_str::<ComposedRecipe>(&raw).unwrap(),
                original
            );
            let target = crate::config::pipeline::ProxyNodeTarget::NodeId(id.to_owned());
            let raw = serde_yaml::to_string(&target).unwrap();
            assert_eq!(
                serde_yaml::from_str::<crate::config::pipeline::ProxyNodeTarget>(&raw).unwrap(),
                target
            );
        }
    }

    #[test]
    fn composition_skips_unrelated_sources_but_checks_every_lock_for_conflicts() {
        let (_dir, mut store) = store("selective-pool");
        let manual = add_manual(&mut store, "Home", 1080);
        let spec = recipe(
            vec![node(format!(" {} ", manual.node_id), None, None)],
            Vec::new(),
            "Proxy",
        );
        let source = "proxies: [{name: Remote, type: socks5, server: 192.0.2.1, port: 1080}]\n";
        import_source(&mut store, "sub", source);
        let sub = ProfileId::parse("sub").unwrap();
        let mut lock = store.profile_lock(&sub).unwrap().unwrap();
        let sub_spec = recipe(
            vec![node(&lock.node_ids["Remote"], None, None)],
            Vec::new(),
            "Proxy",
        );

        // A source with a stale name is only an error if its lock matched.
        fs::write(
            store.profile_path(&sub),
            source.replace("Remote", "Renamed"),
        )
        .unwrap();
        let missing = store.pool_proxies().unwrap_err();
        assert_eq!(missing.code, ErrorCode::StorageFailed);
        assert_eq!(
            compose_profile_yaml(&sub_spec, store.nodes(), &store).unwrap_err(),
            missing
        );
        let output = compose_profile_yaml(&spec, store.nodes(), &store).unwrap();
        assert_eq!(proxy_names(&parsed_composed(&output.yaml)), vec!["Home"]);

        fs::write(store.profile_path(&sub), source).unwrap();
        lock.node_ids.insert("Remote".into(), manual.node_id);
        crate::config::save_profile_lock(&store.paths().profile_lock_file(sub.as_str()), &lock)
            .unwrap();
        let conflict = store.pool_proxies().unwrap_err();
        assert_eq!(conflict.code, ErrorCode::Conflict);
        assert_eq!(
            compose_profile_yaml(&spec, store.nodes(), &store).unwrap_err(),
            conflict
        );
    }

    #[test]
    fn composes_manual_and_subscription_nodes_with_multi_instance_aliases_and_dialer_chain() {
        let (_dir, mut store) = store("multi-instance-chain");
        add_manual(&mut store, "Home-Exit", 1080);
        import_source(
            &mut store,
            "sub",
            r#"
proxies:
  - { name: Japan-SS, type: ss, server: 198.51.100.11, port: 8388, cipher: aes-128-gcm, password: pass }
rules:
  - MATCH,DIRECT
"#,
        );
        let home_id = pool_id_by_name(&store, "Home-Exit");
        let japan_id = pool_id_by_name(&store, "Japan-SS");

        let spec = recipe(
            vec![
                node(&japan_id, Some("Relay-JP"), None),
                node(&home_id, Some("Home-Direct"), None),
                node(&home_id, Some("Home-Chained"), Some("Relay-JP")),
            ],
            Vec::new(),
            "Proxy",
        );
        let out = compose_profile_yaml(&spec, store.nodes(), &store).unwrap();
        assert_eq!(out.node_count, 3);
        assert!(out.missing_node_ids.is_empty());
        assert!(out.warnings.is_empty());

        let value = parsed_composed(&out.yaml);
        assert!(value.get("dns").is_none());
        assert_eq!(
            proxy_names(&value),
            vec!["Relay-JP", "Home-Direct", "Home-Chained"]
        );
        assert_eq!(group_names(&value), vec!["Proxy"]);

        let home_direct = proxy_by_name(&value, "Home-Direct");
        assert_eq!(map_get_str(home_direct, "password"), Some("secret"));
        assert!(home_direct.get(yaml_key("dialer-proxy")).is_none());

        let home_chained = proxy_by_name(&value, "Home-Chained");
        assert_eq!(map_get_str(home_chained, "password"), Some("secret"));
        assert_eq!(map_get_str(home_chained, "dialer-proxy"), Some("Relay-JP"));

        let rules: Vec<&str> = value
            .get("rules")
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert_eq!(rules.last().copied(), Some("MATCH,Proxy"));
    }

    #[test]
    fn strips_inherited_dialer_proxy_when_dialer_is_none_to_prevent_cross_source_misbinding() {
        let (_dir, mut store) = store("strip-inherited-dialer");
        import_source(
            &mut store,
            "sub-a",
            r#"
proxies:
  - { name: Exit-A, type: socks5, server: 198.51.100.2, port: 1080, dialer-proxy: Relay-A }
rules:
  - MATCH,DIRECT
"#,
        );
        import_source(
            &mut store,
            "sub-b",
            r#"
proxies:
  - { name: Relay-A, type: ss, server: 198.51.100.99, port: 8388, cipher: aes-128-gcm, password: p2 }
rules:
  - MATCH,DIRECT
"#,
        );
        add_manual_with_yaml(
            &mut store,
            "Manual-Legacy",
            "type: socks5\nserver: 198.51.100.60\nport: 1080\ndialer_proxy: Relay-A\n",
        );

        let exit_a_id = pool_id_by_name(&store, "Exit-A");
        let relay_b_id = pool_id_by_name_and_server(&store, "Relay-A", "198.51.100.99");
        let manual_id = pool_id_by_name(&store, "Manual-Legacy");

        // Without explicit `dialer`, inherited `dialer-proxy` / `dialer_proxy` must be
        // cleared instead of silently binding to sub-b's `Relay-A`.
        let spec = recipe(
            vec![
                node(&exit_a_id, None, None),
                node(&manual_id, None, None),
                node(&relay_b_id, None, None),
            ],
            Vec::new(),
            "Proxy",
        );
        let out = compose_profile_yaml(&spec, store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        let exit_a = proxy_by_name(&value, "Exit-A");
        assert!(exit_a.get(yaml_key("dialer-proxy")).is_none());
        assert!(exit_a.get(yaml_key("dialer_proxy")).is_none());
        let manual = proxy_by_name(&value, "Manual-Legacy");
        assert!(manual.get(yaml_key("dialer-proxy")).is_none());
        assert!(manual.get(yaml_key("dialer_proxy")).is_none());

        // With explicit `dialer`, the normalized `dialer-proxy` key binds strictly to
        // this recipe's final alias and never leaves `dialer_proxy` behind.
        let explicit = recipe(
            vec![
                node(&manual_id, Some("Manual-Chained"), Some("My-Relay")),
                node(&relay_b_id, Some("My-Relay"), None),
            ],
            Vec::new(),
            "Proxy",
        );
        let out = compose_profile_yaml(&explicit, store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        let chained = proxy_by_name(&value, "Manual-Chained");
        assert_eq!(map_get_str(chained, "dialer-proxy"), Some("My-Relay"));
        assert!(chained.get(yaml_key("dialer_proxy")).is_none());
    }

    #[test]
    fn validates_groups_types_members_dag_cycles_and_blocks_conflicts_empty_and_zero_nodes() {
        let (_dir, mut store) = store("groups-and-conflicts");
        add_manual(&mut store, "Node-A", 1080);
        add_manual(&mut store, "Node-B", 1081);
        let id_a = pool_id_by_name(&store, "Node-A");
        let id_b = pool_id_by_name(&store, "Node-B");

        // Zero nodes blocked (never falls back to DIRECT).
        let err = compose_profile_yaml(
            &recipe(Vec::new(), Vec::new(), "Proxy"),
            store.nodes(),
            &store,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        // Empty explicit group blocked.
        let err = compose_profile_yaml(
            &recipe(
                vec![node(&id_a, None, None)],
                vec![group("Proxy", "select", &[], None, None)],
                "Proxy",
            ),
            store.nodes(),
            &store,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        // Unsupported group type & zero interval blocked.
        for bad_group in [
            group("Proxy", "relay", &["Node-A"], None, None),
            group("Proxy", "url-test", &["Node-A"], None, Some(0)),
            group("Proxy", "select", &["Unknown-Node"], None, None),
        ] {
            let err = compose_profile_yaml(
                &recipe(vec![node(&id_a, None, None)], vec![bad_group], "Proxy"),
                store.nodes(),
                &store,
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
        }

        // Valid multi-type diamond DAG + built-ins succeeds.
        let dag = recipe(
            vec![node(&id_a, None, None), node(&id_b, None, None)],
            vec![
                group("Leaf", "url-test", &["Node-A", "Node-B"], None, None),
                group("Branch-1", "fallback", &["Leaf", "Node-A"], None, Some(120)),
                group(
                    "Branch-2",
                    "load-balance",
                    &["Leaf", "Node-B"],
                    Some("https://cp.cloudflare.com/generate_204"),
                    None,
                ),
                group(
                    "Main",
                    "select",
                    &["Branch-1", "Branch-2", "DIRECT", "REJECT"],
                    None,
                    None,
                ),
            ],
            "Main",
        );
        let out = compose_profile_yaml(&dag, store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        assert_eq!(
            group_names(&value),
            vec!["Leaf", "Branch-1", "Branch-2", "Main"]
        );
        let groups_seq = value
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(
            groups_seq[0].get("url").and_then(Value::as_str),
            Some(DEFAULT_GROUP_URL)
        );
        assert_eq!(
            groups_seq[0].get("interval").and_then(Value::as_u64),
            Some(DEFAULT_GROUP_INTERVAL)
        );
        assert_eq!(
            groups_seq[1].get("interval").and_then(Value::as_u64),
            Some(120)
        );

        // Group self-loop and mutual cycle rejected.
        let self_loop = recipe(
            vec![node(&id_a, None, None)],
            vec![group("Proxy", "select", &["Proxy", "Node-A"], None, None)],
            "Proxy",
        );
        let err = compose_profile_yaml(&self_loop, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("cycle"));

        let mutual_cycle = recipe(
            vec![node(&id_a, None, None)],
            vec![
                group("G1", "select", &["G2", "Node-A"], None, None),
                group("G2", "select", &["G1"], None, None),
            ],
            "G1",
        );
        let err = compose_profile_yaml(&mutual_cycle, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("cycle"));

        // Duplicate proxy names (same node_id without distinct aliases, or alias collision).
        let dup_same_id = recipe(
            vec![node(&id_a, None, None), node(&id_a, None, None)],
            Vec::new(),
            "Proxy",
        );
        assert_eq!(
            compose_profile_yaml(&dup_same_id, store.nodes(), &store)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        let dup_alias = recipe(
            vec![
                node(&id_a, Some("Shared"), None),
                node(&id_b, Some("Shared"), None),
            ],
            Vec::new(),
            "Proxy",
        );
        assert_eq!(
            compose_profile_yaml(&dup_alias, store.nodes(), &store)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        // Reserved proxy/group names and proxy/group name collisions rejected.
        for reserved in ["DIRECT", "GLOBAL", "Verge-Tailscale", "Verge-Tap"] {
            assert_eq!(
                compose_profile_yaml(
                    &recipe(vec![node(&id_a, Some(reserved), None)], Vec::new(), "Proxy"),
                    store.nodes(),
                    &store,
                )
                .unwrap_err()
                .code,
                ErrorCode::InvalidInput
            );
            assert_eq!(
                compose_profile_yaml(
                    &recipe(
                        vec![node(&id_a, None, None)],
                        vec![group(reserved, "select", &["Node-A"], None, None)],
                        "Proxy",
                    ),
                    store.nodes(),
                    &store,
                )
                .unwrap_err()
                .code,
                ErrorCode::InvalidInput
            );
        }
        // Proxy colliding with default "Proxy" group rejected.
        assert_eq!(
            compose_profile_yaml(
                &recipe(vec![node(&id_a, Some("Proxy"), None)], Vec::new(), "Proxy"),
                store.nodes(),
                &store,
            )
            .unwrap_err()
            .code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn validates_dialer_resolution_missing_group_reserved_and_cycles() {
        let (_dir, mut store) = store("dialer-validation");
        add_manual(&mut store, "Hop-1", 1080);
        add_manual(&mut store, "Hop-2", 1081);
        add_manual(&mut store, "Hop-3", 1082);
        let id1 = pool_id_by_name(&store, "Hop-1");
        let id2 = pool_id_by_name(&store, "Hop-2");
        let id3 = pool_id_by_name(&store, "Hop-3");

        // Valid 3-hop chain (even when dialer appears later in recipe.nodes).
        let chain = recipe(
            vec![
                node(&id1, Some("Exit"), Some("Mid")),
                node(&id2, Some("Mid"), Some("Entry")),
                node(&id3, Some("Entry"), None),
            ],
            Vec::new(),
            "Proxy",
        );
        assert!(compose_profile_yaml(&chain, store.nodes(), &store).is_ok());

        // Missing dialer, group dialer, reserved dialer, self-reference, and 2-hop cycle.
        for bad in [
            recipe(
                vec![node(&id1, Some("Exit"), Some("Missing"))],
                Vec::new(),
                "Proxy",
            ),
            recipe(
                vec![node(&id1, Some("Exit"), Some("Proxy"))],
                Vec::new(),
                "Proxy",
            ),
            recipe(
                vec![node(&id1, Some("Exit"), Some("DIRECT"))],
                Vec::new(),
                "Proxy",
            ),
            recipe(
                vec![node(&id1, Some("Exit"), Some("Exit"))],
                Vec::new(),
                "Proxy",
            ),
            recipe(
                vec![
                    node(&id1, Some("A"), Some("B")),
                    node(&id2, Some("B"), Some("A")),
                ],
                Vec::new(),
                "Proxy",
            ),
        ] {
            let err = compose_profile_yaml(&bad, store.nodes(), &store).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
        }
    }

    #[test]
    fn partial_missing_nodes_warn_and_skip_without_silent_direct_while_total_missing_blocks() {
        let (_dir, mut store) = store("partial-missing");
        add_manual(&mut store, "Surviving", 1080);
        let surviving_id = pool_id_by_name(&store, "Surviving");

        // Partial missing node with alias in explicit group skips & warns, preserving surviving node.
        let partial = recipe(
            vec![
                node(&surviving_id, Some("Surviving"), None),
                node("deadbeef", Some("Gone"), None),
            ],
            vec![group("Proxy", "select", &["Surviving", "Gone"], None, None)],
            "Proxy",
        );
        let out = compose_profile_yaml(&partial, store.nodes(), &store).unwrap();
        assert_eq!(out.node_count, 1);
        assert_eq!(out.missing_node_ids, vec!["deadbeef".to_owned()]);
        assert!(out.warnings.iter().any(|w| w.contains("deadbeef")));
        assert!(out.warnings.iter().any(|w| w.contains("Gone")));
        let value = parsed_composed(&out.yaml);
        assert_eq!(proxy_names(&value), vec!["Surviving"]);
        let members: Vec<&str> = value["proxy-groups"][0]["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(members, vec!["Surviving"]);
        assert!(!members.contains(&"DIRECT"));

        // Explicit group whose ONLY member is missing is blocked (never falls back to DIRECT).
        let empty_after_skip = recipe(
            vec![
                node(&surviving_id, Some("Surviving"), None),
                node("deadbeef", Some("Gone"), None),
            ],
            vec![
                group("Proxy", "select", &["Surviving"], None, None),
                group("OnlyGone", "select", &["Gone"], None, None),
            ],
            "Proxy",
        );
        assert_eq!(
            compose_profile_yaml(&empty_after_skip, store.nodes(), &store)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        // Surviving node depending on missing dialer is blocked (never downgraded to direct).
        let broken_dialer = recipe(
            vec![
                node(&surviving_id, Some("Surviving"), Some("Gone")),
                node("deadbeef", Some("Gone"), None),
            ],
            Vec::new(),
            "Proxy",
        );
        assert_eq!(
            compose_profile_yaml(&broken_dialer, store.nodes(), &store)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        let mut partial = broken_dialer;
        partial
            .nodes
            .push(node(&surviving_id, Some("Independent"), None));
        let out = compose_profile_yaml(&partial, store.nodes(), &store).unwrap();
        assert_eq!(out.node_count, 1);
        assert!(out.yaml.contains("Independent"));
        assert!(!out.yaml.contains("Surviving"));
        assert!(
            out.warnings
                .iter()
                .any(|message| message.contains("Surviving"))
        );

        // Total missing nodes blocked.
        let total_missing = recipe(
            vec![node("deadbeef", Some("Gone"), None)],
            Vec::new(),
            "Proxy",
        );
        let err = compose_profile_yaml(&total_missing, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("deadbeef"));
    }

    #[test]
    fn persists_independent_composed_yaml_editable_source_and_manual_regenerate() {
        let (dir, mut store) = store("independent-recipe");
        let paths = DataPaths::new(&dir.0);
        let landing_rec = add_manual(&mut store, "Landing", 1080);
        let backup_rec = add_manual(&mut store, "Backup", 1081);
        let landing_id = pool_id_by_name(&store, "Landing");
        let backup_id = pool_id_by_name(&store, "Backup");

        let id = ProfileId::parse("composed_one").unwrap();
        let initial_recipe = recipe(
            vec![
                node(&landing_id, Some("Landing"), None),
                node(&backup_id, Some("Backup"), None),
            ],
            vec![group("Proxy", "select", &["Landing", "Backup"], None, None)],
            "Proxy",
        );
        let (profile, first) = store
            .compose_profile(
                id.clone(),
                "Composed One".into(),
                initial_recipe.clone(),
                100,
            )
            .unwrap();
        assert!(profile.is_composed());
        assert_eq!(profile.kind_str(), "composed");
        assert_eq!(profile.source, ProfileSource::Composed);
        assert_eq!(first.node_count, 2);

        // profiles/<id>/composed.yaml stores the recipe; profiles.json stores only unit ProfileSource::Composed.
        let composed_raw = fs::read_to_string(paths.profile_composed_file(id.as_str())).unwrap();
        assert!(composed_raw.contains("version:"));
        assert!(composed_raw.contains("verge-nodes:"));
        assert!(composed_raw.contains("verge-groups:"));
        assert!(composed_raw.contains("verge-routing:"));
        let manifest_raw = fs::read_to_string(paths.profiles_manifest_file()).unwrap();
        assert!(!manifest_raw.contains("verge-nodes"));
        assert_eq!(store.composed_recipe(&id).unwrap(), initial_recipe);

        // Editing source.yaml directly does not rewrite composed.yaml.
        let edited_yaml = "mode: rule\nproxies:\n  - { name: HandEdited, type: socks5, server: 127.0.0.1, port: 1080 }\nproxy-groups:\n  - { name: Proxy, type: select, proxies: [HandEdited] }\nrules:\n  - MATCH,Proxy\n";
        store.replace_yaml(&id, edited_yaml, 150).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), edited_yaml);
        assert_eq!(store.composed_recipe(&id).unwrap(), initial_recipe);

        // Deleting a node pool entry does not touch source.yaml until explicit regenerate.
        store
            .delete_manual_node(&landing_rec.node_id, None)
            .unwrap();
        assert_eq!(store.yaml(&id).unwrap(), edited_yaml);

        // Keep the missing reference so it can be replaced in the editor later.
        let regenerated = store.regenerate_composed_profile(&id, 200).unwrap();
        assert_eq!(regenerated.node_count, 1);
        assert_eq!(regenerated.missing_node_ids, vec![landing_id]);
        assert_eq!(store.yaml(&id).unwrap(), regenerated.yaml);
        assert_eq!(
            fs::read_to_string(paths.profile_previous_file(id.as_str())).unwrap(),
            edited_yaml
        );
        let updated_recipe = store.composed_recipe(&id).unwrap();
        assert_eq!(updated_recipe, initial_recipe);

        // Deleting the last node blocks regenerate and leaves source.yaml & composed.yaml intact.
        store.delete_manual_node(&backup_rec.node_id, None).unwrap();
        let err = store.regenerate_composed_profile(&id, 300).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(store.yaml(&id).unwrap(), regenerated.yaml);
        assert_eq!(store.composed_recipe(&id).unwrap(), updated_recipe);

        // Non-composed profile cannot be read as composed_recipe or overwritten by compose_profile.
        import_source(
            &mut store,
            "plain",
            "proxies: []\nrules:\n  - MATCH,DIRECT\n",
        );
        let plain_id = ProfileId::parse("plain").unwrap();
        assert_eq!(
            store.composed_recipe(&plain_id).unwrap_err().code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            store
                .composed_recipe(&ProfileId::parse("unknown").unwrap())
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        add_manual(&mut store, "Surviving", 1082);
        let surviving_id = pool_id_by_name(&store, "Surviving");
        assert_eq!(
            store
                .compose_profile(
                    plain_id,
                    "Plain".into(),
                    recipe(vec![node(&surviving_id, None, None)], Vec::new(), "Proxy"),
                    400,
                )
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn rolls_back_recipe_source_previous_lock_manifest_and_runtime_on_failure() {
        let (dir, mut store) = store("composed-tx-rollback");
        let paths = DataPaths::new(&dir.0);
        add_manual(&mut store, "Node-A", 1080);
        let node_b_rec = add_manual(&mut store, "Node-B", 1081);
        let id_a = pool_id_by_name(&store, "Node-A");
        let id_b = pool_id_by_name(&store, "Node-B");
        let id = ProfileId::parse("comp-tx").unwrap();

        let recipe_v1 = recipe(vec![node(&id_a, None, None)], Vec::new(), "Proxy");
        store
            .compose_profile(id.clone(), "Comp V1".into(), recipe_v1, 100)
            .unwrap();

        // Placing a directory at runtime-config.yaml verifies normal compose/regenerate
        // never read runtime artifacts.
        let runtime_path = paths.runtime_config_yaml();
        fs::create_dir_all(&runtime_path).unwrap();

        let recipe_v2 = recipe(
            vec![node(&id_a, None, None), node(&id_b, None, None)],
            Vec::new(),
            "Proxy",
        );
        store
            .compose_profile(id.clone(), "Comp V2".into(), recipe_v2.clone(), 200)
            .unwrap();
        assert!(runtime_path.is_dir());

        let recipe_path = paths.profile_composed_file(id.as_str());
        let source_path = paths.profile_source_file(id.as_str());
        let previous_path = paths.profile_previous_file(id.as_str());
        let lock_path = paths.profile_lock_file(id.as_str());
        let manifest_path = paths.profiles_manifest_file();

        let v2_recipe = fs::read(&recipe_path).unwrap();
        let v2_source = fs::read(&source_path).unwrap();
        let v2_previous = fs::read(&previous_path).unwrap();
        let v2_lock = fs::read(&lock_path).unwrap();
        let v2_manifest = fs::read(&manifest_path).unwrap();
        let v2_profile = store.list().iter().find(|p| p.id == id).unwrap().clone();

        // 1) Manifest failure during compose_profile overwrite restores recipe, source, previous, lock, and manifest.
        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        let recipe_v3 = recipe(
            vec![node(&id_a, Some("Node-A-V3"), None)],
            Vec::new(),
            "Proxy",
        );
        let err = store
            .compose_profile(id.clone(), "Comp V3".into(), recipe_v3, 300)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read(&recipe_path).unwrap(), v2_recipe);
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );

        // 2) Manifest failure during regenerate_composed_profile restores recipe, source, previous, lock, and manifest.
        store.delete_manual_node(&node_b_rec.node_id, None).unwrap();
        let err = store.regenerate_composed_profile(&id, 400).unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read(&recipe_path).unwrap(), v2_recipe);
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );

        // 3) Active snapshot/restore round-trips all 6 artifacts: recipe, source, previous, lock, manifest, runtime.
        fs::remove_dir(&manifest_path).unwrap();
        fs::write(&manifest_path, &v2_manifest).unwrap();
        fs::remove_dir(&runtime_path).unwrap();
        fs::write(&runtime_path, b"runtime-v2\n").unwrap();
        let active_snapshot = store.snapshot_composed_profile(&id).unwrap();
        assert_eq!(
            active_snapshot.recipe_bytes.as_deref(),
            Some(&v2_recipe[..])
        );
        assert_eq!(
            active_snapshot.runtime_bytes.as_deref(),
            Some(&b"runtime-v2\n"[..])
        );

        let replacement = recipe(
            vec![node(&id_a, Some("Replacement"), None)],
            Vec::new(),
            "Proxy",
        );
        store
            .compose_profile(id.clone(), "Replacement".into(), replacement, 500)
            .unwrap();
        fs::write(&runtime_path, b"runtime-v3\n").unwrap();
        assert_ne!(fs::read(&recipe_path).unwrap(), v2_recipe);

        store
            .restore_composed_profile_snapshot(&active_snapshot)
            .unwrap();
        assert_eq!(fs::read(&recipe_path).unwrap(), v2_recipe);
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(fs::read(&runtime_path).unwrap(), b"runtime-v2\n");
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );
        assert_eq!(store.composed_recipe(&id).unwrap(), recipe_v2);
    }

    #[test]
    fn composed_port_works_before_first_network_save_and_respects_overrides() {
        let (_dir, mut store) = store("composed-port");
        let exit = add_manual(&mut store, "Exit", 1080);
        let mut spec = recipe(vec![node(&exit.node_id, None, None)], vec![], "Proxy");
        let id = ProfileId::parse("composed").unwrap();
        store
            .compose_profile(id.clone(), "Fresh".into(), spec.clone(), 100)
            .unwrap();
        store.select(&id).unwrap();
        assert!(store.network_override().is_none());
        let mut settings = store.network_settings().unwrap();
        let candidate = store
            .prepare_runtime_candidate(
                &id,
                &store.yaml(&id).unwrap(),
                "127.0.0.1:9090".parse().unwrap(),
                "test",
            )
            .unwrap();
        let runtime = parsed_composed(&fs::read_to_string(candidate.path()).unwrap());
        assert_eq!(
            runtime["mixed-port"].as_u64(),
            Some(settings.mixed_port.into())
        );
        assert_eq!(
            store.system_proxy_mixed_endpoint(&id).unwrap().port,
            settings.mixed_port
        );
        store
            .validate_agent_composed_profile_write(Some(&id), &spec)
            .unwrap();

        spec.verge_merge = parse_composed_verge_merge_yaml("mixed-port: 8888").unwrap();
        store
            .compose_profile(id.clone(), "Custom".into(), spec.clone(), 200)
            .unwrap();
        assert_eq!(store.system_proxy_mixed_endpoint(&id).unwrap().port, 8888);
        settings.mixed_port = 9999;
        store.set_network_override(Some(settings)).unwrap();
        assert_eq!(store.system_proxy_mixed_endpoint(&id).unwrap().port, 9999);

        for raw in ["mixed-port: 0", "port: 8888", "socks-port: 1081"] {
            spec.verge_merge = parse_composed_verge_merge_yaml(raw).unwrap();
            let generated = compose_profile_yaml(&spec, store.nodes(), &store).unwrap();
            assert_eq!(
                parsed_composed(&generated.yaml)
                    .get("mixed-port")
                    .and_then(Value::as_u64),
                (raw == "mixed-port: 0").then_some(0)
            );
        }
    }

    #[test]
    fn verge_merge_empty_or_none_keeps_output_identical_and_omits_dns() {
        let (_dir, mut store) = store("verge-merge-empty");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");

        let base = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
        let base_out = compose_profile_yaml(&base, store.nodes(), &store).unwrap();
        let base_val = parsed_composed(&base_out.yaml);
        assert_eq!(base_val.get("mode").and_then(Value::as_str), Some("rule"));
        assert!(base_val.get("dns").is_none());

        let mut with_empty_map = base.clone();
        with_empty_map.verge_merge = Some(serde_json::Map::new());
        let empty_out = compose_profile_yaml(&with_empty_map, store.nodes(), &store).unwrap();
        assert_eq!(empty_out.yaml, base_out.yaml);
        assert!(
            parse_composed_verge_merge_yaml("   \n# comment only\n")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn verge_merge_applies_top_level_overrides_including_mode_and_user_dns_and_sniffer() {
        let (_dir, mut store) = store("verge-merge-apply");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");

        let merge = parse_composed_verge_merge_yaml(
            r#"
mode: global
tcp-concurrent: true
global-client-fingerprint: chrome
hosts:
  "*.lan.test": 127.0.0.1
sniffer:
  enable: true
  sniff:
    TLS:
      ports: [443, 8443]
dns:
  enable: true
  nameserver:
    - 1.1.1.1
"#,
        )
        .unwrap()
        .unwrap();

        let mut spec = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
        spec.verge_merge = Some(merge);

        // User-side compose allows dns:, sniffer:, hosts:, tcp-concurrent:, and mode override.
        let out = compose_profile_yaml(&spec, store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("global"));
        assert_eq!(
            value.get("tcp-concurrent").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            value
                .get("global-client-fingerprint")
                .and_then(Value::as_str),
            Some("chrome")
        );
        assert_eq!(
            value
                .get("hosts")
                .and_then(|h| h.get("*.lan.test"))
                .and_then(Value::as_str),
            Some("127.0.0.1")
        );
        assert_eq!(
            value
                .get("sniffer")
                .and_then(|sn| sn.get("enable"))
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            value
                .get("dns")
                .and_then(|d| d.get("enable"))
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(proxy_names(&value), vec!["Exit-A"]);
        assert_eq!(group_names(&value), vec!["Proxy"]);
    }

    #[test]
    fn verge_merge_rejects_reserved_composer_keys_and_non_mappings() {
        let (_dir, mut store) = store("verge-merge-reserved");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");

        for bad_raw in [
            "- item1\n- item2\n",
            "just-a-scalar\n",
            "proxies:\n  - name: evil\n",
            "proxy-groups:\n  - name: evil\n",
            "rules:\n  - MATCH,DIRECT\n",
            "rule-providers: {}\n",
            "  PROXY-GROUPS :\n  - name: evil\n",
            "Rules:\n  - MATCH,DIRECT\n",
        ] {
            let err = parse_composed_verge_merge_yaml(bad_raw).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::InvalidInput,
                "expected InvalidInput for: {bad_raw}"
            );
        }

        // Also validate direct struct injection into compose_profile_yaml (case-insensitive & trimmed).
        for reserved in [
            "proxies",
            "proxy-groups",
            "rules",
            "rule-providers",
            "  Proxies ",
            "RULE-PROVIDERS",
        ] {
            let mut map = serde_json::Map::new();
            map.insert(reserved.to_owned(), serde_json::json!([]));
            let mut spec = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
            spec.verge_merge = Some(map);
            let err = compose_profile_yaml(&spec, store.nodes(), &store).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::InvalidInput,
                "expected InvalidInput for reserved key '{reserved}'"
            );
        }
    }

    #[test]
    fn verge_merge_persists_verbatim_across_regenerate() {
        let (_dir, mut store) = store("verge-merge-regenerate");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");

        let merge = parse_composed_verge_merge_yaml(
            r#"
tcp-concurrent: true
hosts:
  "app.internal": 10.0.0.2
sniffer:
  enable: true
"#,
        )
        .unwrap()
        .unwrap();

        let mut initial = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
        initial.verge_merge = Some(merge.clone());

        let profile_id = ProfileId::parse("composed-merge-regen").unwrap();
        store
            .compose_profile(profile_id.clone(), "Merged".into(), initial.clone(), 100)
            .unwrap();
        assert_eq!(store.composed_recipe(&profile_id).unwrap(), initial);

        let regen = store.regenerate_composed_profile(&profile_id, 200).unwrap();
        assert_eq!(store.composed_recipe(&profile_id).unwrap(), initial);
        assert_eq!(
            store.composed_recipe(&profile_id).unwrap().verge_merge,
            Some(merge)
        );
        let regen_val = parsed_composed(&regen.yaml);
        assert_eq!(
            regen_val.get("tcp-concurrent").and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            regen_val
                .get("hosts")
                .and_then(|h| h.get("app.internal"))
                .and_then(Value::as_str),
            Some("10.0.0.2")
        );
        assert_eq!(
            regen_val
                .get("sniffer")
                .and_then(|sn| sn.get("enable"))
                .and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn verge_merge_rejects_yaml_merge_directive_and_strict_parser_edge_cases() {
        let (_dir, mut store) = store("verge-merge-strict-parse");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");

        // Blank or comment-only input returns Ok(None).
        assert!(parse_composed_verge_merge_yaml("").unwrap().is_none());
        assert!(
            parse_composed_verge_merge_yaml("  \n# only comments\n  # second\n")
                .unwrap()
                .is_none()
        );

        // Explicit null / ~ / --- / non-mapping / non-string keys / NaN / inf / YAML merge keys << must fail.
        for bad_raw in [
            "null\n",
            "~\n",
            "---\n",
            "123: foo\n\"123\": bar\n",
            "123: foo\n",
            "true: bar\n",
            "nested:\n  456: value\n",
            "timeout: .nan\n",
            "timeout: .inf\n",
            "nested:\n  items: [1, -.inf]\n",
            "custom: !tag value\n",
            "mode: rule\nMode: global\n",
            "<<:\n  dns:\n    enable: true\n",
            "sniffer:\n  <<:\n    enable: true\n",
        ] {
            let err = parse_composed_verge_merge_yaml(bad_raw).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::InvalidInput,
                "strict parser must reject invalid input: {bad_raw:?}"
            );
        }

        // Direct struct / JSON injection of `<<` (at root or nested) must be rejected by both
        // compose_profile_yaml (user path) and validate_agent_composed_recipe (MCP path).
        for bad_merge in [
            serde_json::json!({ "<<": { "dns": { "enable": true } } }),
            serde_json::json!({ " << ": { "dns": { "enable": true } } }),
            serde_json::json!({ "sniffer": { "<<": { "enable": true } } }),
            serde_json::json!({ "items": [{ "<<": { "secret": "leak" } }] }),
        ] {
            let mut spec = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
            spec.verge_merge = Some(bad_merge.as_object().unwrap().clone());
            assert_eq!(
                compose_profile_yaml(&spec, store.nodes(), &store)
                    .unwrap_err()
                    .code,
                ErrorCode::InvalidInput,
                "user generator must reject YAML merge key '<<'"
            );
            assert_eq!(
                validate_agent_composed_recipe(&spec).unwrap_err().code,
                ErrorCode::InvalidInput,
                "agent guard must reject YAML merge key '<<'"
            );
        }
    }

    #[test]
    fn agent_guard_enforces_pipeline_allowlist_blocks_tunnels_and_protects_existing_keys() {
        let (_dir, mut store) = store("verge-merge-agent-guard");
        add_manual(&mut store, "Exit-A", 1080);
        let id_a = pool_id_by_name(&store, "Exit-A");
        let base = recipe(vec![node(&id_a, Some("Exit-A"), None)], Vec::new(), "Proxy");
        validate_agent_composed_recipe(&base).unwrap();

        for blocked_key in [
            "tunnels",
            "dns",
            "tun",
            "listeners",
            "external-controller",
            "external-controller-unix",
            "external-controller-pipe",
            "external-controller-tls",
            "external-controller-cors",
            "secret",
            "mixed-port",
            "port",
            "socks-port",
            "redir-port",
            "tproxy-port",
            "allow-lan",
            "bind-address",
            "authentication",
            "skip-auth-prefixes",
            "lan-allowed-ips",
            "lan-disallowed-ips",
            "ebpf",
            "iptables",
            "routing-mark",
            "interface-name",
            "sniffer",
            "global-client-fingerprint",
            "hosts",
            "geox-url",
            "  DNS ",
            "Tunnels",
            "Secret",
        ] {
            let mut map = serde_json::Map::new();
            map.insert(blocked_key.to_owned(), serde_json::json!(true));
            let mut candidate = base.clone();
            candidate.verge_merge = Some(map);
            let err = validate_agent_composed_recipe(&candidate).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::PermissionDenied,
                "agent guard must reject restricted key '{blocked_key}'"
            );
        }

        // Only allowlisted keys from AGENT_ALLOWED_PIPELINE_KEYS (excluding reserved composer keys) pass.
        let safe_merge = parse_composed_verge_merge_yaml(
            r#"
mode: rule
log-level: info
tcp-concurrent: true
unified-delay: true
find-process-mode: strict
keep-alive-interval: 30
keep-alive-idle: 600
"#,
        )
        .unwrap()
        .unwrap();
        let mut safe_recipe = base.clone();
        safe_recipe.verge_merge = Some(safe_merge);
        validate_agent_composed_recipe(&safe_recipe).unwrap();

        // Desktop-configured protected verge-merge keys must not be removed or altered on MCP overwrite.
        let desktop_merge = parse_composed_verge_merge_yaml(
            r#"
dns:
  enable: true
  nameserver:
    - 1.1.1.1
authentication:
  - "user:secret-pass"
tunnels:
  - "tcp,127.0.0.1:6553,1.1.1.1:53,Proxy"
tcp-concurrent: true
"#,
        )
        .unwrap()
        .unwrap();
        let mut desktop_recipe = base.clone();
        desktop_recipe.verge_merge = Some(desktop_merge.clone());
        let pid = ProfileId::parse("composed-desktop-protected").unwrap();
        store
            .compose_profile(
                pid.clone(),
                "Desktop Protected".into(),
                desktop_recipe.clone(),
                100,
            )
            .unwrap();

        // Omitting verge-merge on overwrite must be rejected.
        let err = store
            .validate_agent_composed_profile_write(Some(&pid), &base)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);

        // Altering a protected key (e.g. changing dns) must be rejected.
        let mut altered_merge = desktop_merge.clone();
        altered_merge.insert("dns".into(), serde_json::json!({ "enable": false }));
        let mut altered_recipe = base.clone();
        altered_recipe.verge_merge = Some(altered_merge);
        let err = store
            .validate_agent_composed_profile_write(Some(&pid), &altered_recipe)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);

        // Removing tunnels while keeping dns/authentication must be rejected.
        let mut dropped_tunnels = desktop_merge.clone();
        dropped_tunnels.remove("tunnels");
        let mut dropped_recipe = base.clone();
        dropped_recipe.verge_merge = Some(dropped_tunnels);
        let err = store
            .validate_agent_composed_profile_write(Some(&pid), &dropped_recipe)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);

        // Preserving all protected keys verbatim while changing an allowlisted key succeeds.
        let mut preserved_merge = desktop_merge;
        preserved_merge.insert("tcp-concurrent".into(), serde_json::json!(false));
        let mut preserved_recipe = base;
        preserved_recipe.verge_merge = Some(preserved_merge);
        store
            .validate_agent_composed_profile_write(Some(&pid), &preserved_recipe)
            .unwrap();
    }
}
