//! Deterministic compilation of `PipelineConfig` onto a Clash/Mihomo YAML mapping.
//!
//! Includes a self-contained, linear-time Thompson NFA regex matcher supporting
//! RE2/Mihomo syntax (including `(?i)` inline flags, Unicode literals, character
//! classes, anchors, and bounded quantifiers) without external regex dependencies
//! or catastrophic backtracking risk.

use std::{collections::HashSet, fs, io::Read, path::Path};

use serde::{Deserialize, Serialize};

use super::{
    FilterGroupOp, JsOp, OnMissing, PIPELINE_JS_CODE_LIMIT, PipelineConfig, PipelineOp,
    PipelineStep, ProxyGroupType, RESERVED_PIPELINE_KEYS, RawYamlOp, RemoveRulesOp, UpsertGroupOp,
    parse_raw_yaml_mapping, validate_clash_rule_entry, validate_safe_relative_js_path,
};
use crate::domain::{AppError, ErrorCode};

const MAX_REGEX_PATTERN_LEN: usize = 512;
const MAX_REGEX_REPEAT: usize = 256;
const MAX_REGEX_STATES: usize = 4096;
const MAX_REGEX_WORK: usize = 8192;
const MAX_REGEX_GROUP_DEPTH: usize = 32;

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

/// Apply all enabled steps of `pipeline` onto `source` using the injected JS runner.
///
/// The `js_runner` callback receives `(js_source_code, current_yaml_value, step_id)`
/// and must return the transformed YAML mapping.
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
    pipeline.validate()?;
    let mut root = source.as_mapping().cloned().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "profile YAML root must be a mapping",
        )
    })?;
    let mut warnings = Vec::new();

    for step in &pipeline.steps {
        if !step.enabled {
            continue;
        }
        match &step.op {
            PipelineOp::UpsertGroup(op) => apply_upsert_group(&mut root, op)?,
            PipelineOp::FilterGroup(op) => {
                apply_filter_group(&mut root, step, op, &mut warnings)?;
            }
            PipelineOp::PrependRules(op) => apply_prepend_rules(&mut root, &op.rules)?,
            PipelineOp::AppendRules(op) => apply_append_rules(&mut root, &op.rules)?,
            PipelineOp::RemoveRules(op) => apply_remove_rules(&mut root, op)?,
            PipelineOp::RawYaml(op) => apply_raw_yaml(&mut root, op)?,
            PipelineOp::Js(op) => {
                apply_js_step(&mut root, step, op, scripts_root, &mut js_runner)?;
            }
        }
    }

    Ok(PipelineCompileOutput {
        value: serde_yaml::Value::Mapping(root),
        warnings,
    })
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

fn split_rule_tokens(rule: &str) -> Vec<&str> {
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
        let regex = CompiledRegex::compile(include_pattern)?;
        members.retain(|member| regex.is_match(member));
    }
    if let Some(exclude_pattern) = &op.exclude_regex {
        let regex = CompiledRegex::compile(exclude_pattern)?;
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

fn apply_js_step<F>(
    root: &mut serde_yaml::Mapping,
    step: &PipelineStep,
    op: &JsOp,
    scripts_root: Option<&Path>,
    js_runner: &mut F,
) -> Result<(), AppError>
where
    F: FnMut(&str, serde_yaml::Value, &str) -> Result<serde_yaml::Value, AppError>,
{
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

fn load_js_file_safely(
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
            for item in patch {
                let name = item.get("name").and_then(serde_yaml::Value::as_str);
                let position = name.and_then(|name| {
                    base.iter().position(|candidate| {
                        candidate.get("name").and_then(serde_yaml::Value::as_str) == Some(name)
                    })
                });
                match position {
                    Some(index) => {
                        base[index] = merge_values(base[index].clone(), item, key)?;
                    }
                    None => base.push(item.clone()),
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
// Pure-Rust Linear-Time Thompson NFA Regex Engine (RE2/Mihomo subset)
// ============================================================================

pub(super) fn validate_regex(pattern: &str) -> Result<(), AppError> {
    CompiledRegex::compile(pattern).map(|_| ())
}

#[derive(Clone, Copy, Debug, Default)]
struct RegexFlags {
    case_insensitive: bool,
    dot_all: bool,
    multiline: bool,
}

#[derive(Clone, Copy, Debug)]
enum ShorthandClass {
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

impl ShorthandClass {
    fn matches(self, ch: char) -> bool {
        match self {
            Self::Digit => ch.is_ascii_digit(),
            Self::NonDigit => !ch.is_ascii_digit(),
            Self::Word => ch.is_ascii_alphanumeric() || ch == '_',
            Self::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
            Self::Space => ch.is_whitespace(),
            Self::NonSpace => !ch.is_whitespace(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Shorthand(ShorthandClass),
}

impl ClassItem {
    fn matches(self, ch: char, ci: bool) -> bool {
        match self {
            Self::Single(target) => {
                if ci {
                    char_eq_ci(ch, target)
                } else {
                    ch == target
                }
            }
            Self::Range(start, end) => {
                let range = start..=end;
                if range.contains(&ch) {
                    return true;
                }
                if !ci {
                    return false;
                }
                if ch.is_ascii() {
                    range.contains(&ch.to_ascii_lowercase())
                        || range.contains(&ch.to_ascii_uppercase())
                } else {
                    ch.to_lowercase().any(|c| range.contains(&c))
                        || ch.to_uppercase().any(|c| range.contains(&c))
                }
            }
            Self::Shorthand(shorthand) => shorthand.matches(ch),
        }
    }
}

fn char_eq_ci(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b || a.to_lowercase().eq(b.to_lowercase())
    }
}

enum RegexAst {
    Empty,
    Char {
        ch: char,
        ci: bool,
    },
    Any {
        dot_all: bool,
    },
    Class {
        negated: bool,
        items: Vec<ClassItem>,
        ci: bool,
    },
    AssertStart {
        multiline: bool,
    },
    AssertEnd {
        multiline: bool,
    },
    Concat(Vec<RegexAst>),
    Alt(Vec<RegexAst>),
    Repeat {
        node: Box<RegexAst>,
        min: usize,
        max: Option<usize>,
    },
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
    depth: usize,
}

impl RegexParser {
    fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn err(&self, message: impl Into<String>) -> AppError {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid regex: {}", message.into()),
        )
    }

    fn parse(mut self) -> Result<RegexAst, AppError> {
        let ast = self.parse_alt(RegexFlags::default())?;
        if let Some(ch) = self.peek() {
            return Err(self.err(format!("unexpected '{ch}' at position {}", self.pos)));
        }
        Ok(ast)
    }

    fn parse_alt(&mut self, flags: RegexFlags) -> Result<RegexAst, AppError> {
        let mut active_flags = flags;
        let mut branches = vec![self.parse_concat(&mut active_flags)?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat(&mut active_flags)?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(RegexAst::Empty))
        } else {
            Ok(RegexAst::Alt(branches))
        }
    }

    fn parse_concat(&mut self, flags: &mut RegexFlags) -> Result<RegexAst, AppError> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if matches!(ch, '|' | ')') {
                break;
            }
            let atom = self.parse_quantified(flags)?;
            if !matches!(atom, RegexAst::Empty) {
                nodes.push(atom);
            }
        }
        match nodes.len() {
            0 => Ok(RegexAst::Empty),
            1 => Ok(nodes.pop().unwrap_or(RegexAst::Empty)),
            _ => Ok(RegexAst::Concat(nodes)),
        }
    }

    fn parse_quantified(&mut self, flags: &mut RegexFlags) -> Result<RegexAst, AppError> {
        let (atom, repeatable) = self.parse_atom(flags)?;
        let Some(ch) = self.peek() else {
            return Ok(atom);
        };
        let quantifier = match ch {
            '*' => {
                self.pos += 1;
                Some((0, None))
            }
            '+' => {
                self.pos += 1;
                Some((1, None))
            }
            '?' => {
                self.pos += 1;
                Some((0, Some(1)))
            }
            '{' => self.parse_brace_quantifier()?,
            _ => None,
        };
        let Some((min, max)) = quantifier else {
            return Ok(atom);
        };
        if !repeatable {
            return Err(self.err("nothing to repeat"));
        }
        // Accept non-greedy suffix (e.g. `*?`, `+?`, `??`, `{1,3}?`).
        if self.peek() == Some('?') {
            self.pos += 1;
        }
        if matches!(self.peek(), Some('*' | '+' | '?')) {
            return Err(self.err("nested quantifier without grouping"));
        }
        Ok(RegexAst::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_brace_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, AppError> {
        let saved = self.pos;
        self.pos += 1; // consume '{'
        let Some(min) = self.parse_digits()? else {
            self.pos = saved;
            return Ok(None);
        };
        if min > MAX_REGEX_REPEAT {
            return Err(self.err(format!("repetition count exceeds {MAX_REGEX_REPEAT}")));
        }
        match self.peek() {
            Some('}') => {
                self.pos += 1;
                Ok(Some((min, Some(min))))
            }
            Some(',') => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Ok(Some((min, None)));
                }
                let Some(max) = self.parse_digits()? else {
                    return Err(self.err("invalid repetition quantifier"));
                };
                if self.peek() != Some('}') {
                    return Err(self.err("unclosed '{' repetition quantifier"));
                }
                self.pos += 1;
                if max > MAX_REGEX_REPEAT {
                    return Err(self.err(format!("repetition count exceeds {MAX_REGEX_REPEAT}")));
                }
                if min > max {
                    return Err(self.err("invalid repetition range (min > max)"));
                }
                Ok(Some((min, Some(max))))
            }
            _ => Err(self.err("invalid '{' repetition quantifier")),
        }
    }

    fn parse_digits(&mut self) -> Result<Option<usize>, AppError> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Ok(None);
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        let value = text
            .parse::<usize>()
            .map_err(|_| self.err("repetition count overflow"))?;
        Ok(Some(value))
    }

    fn parse_atom(&mut self, flags: &mut RegexFlags) -> Result<(RegexAst, bool), AppError> {
        let Some(ch) = self.next() else {
            return Ok((RegexAst::Empty, false));
        };
        match ch {
            '*' | '+' | '?' => Err(self.err(format!("nothing to repeat before '{ch}'"))),
            '.' => Ok((
                RegexAst::Any {
                    dot_all: flags.dot_all,
                },
                true,
            )),
            '^' => Ok((
                RegexAst::AssertStart {
                    multiline: flags.multiline,
                },
                false,
            )),
            '$' => Ok((
                RegexAst::AssertEnd {
                    multiline: flags.multiline,
                },
                false,
            )),
            '[' => {
                let class_ast = self.parse_class(*flags)?;
                Ok((class_ast, true))
            }
            '(' => self.parse_group(flags),
            '\\' => {
                let escaped = self.parse_escape(*flags)?;
                Ok((escaped, true))
            }
            literal => Ok((
                RegexAst::Char {
                    ch: literal,
                    ci: flags.case_insensitive,
                },
                true,
            )),
        }
    }

    fn parse_group(&mut self, flags: &mut RegexFlags) -> Result<(RegexAst, bool), AppError> {
        self.depth += 1;
        if self.depth > MAX_REGEX_GROUP_DEPTH {
            return Err(self.err("group nesting depth exceeded"));
        }
        let result = if self.peek() == Some('?') {
            self.pos += 1;
            if self.peek() == Some(':') {
                self.pos += 1;
                let inner = self.parse_alt(*flags)?;
                if self.next() != Some(')') {
                    return Err(self.err("unclosed non-capturing group"));
                }
                Ok((inner, true))
            } else {
                // Inline flags: `(?i)`, `(?-i)`, `(?i:...)`, `(?ims-i:...)`
                let mut next_flags = *flags;
                let mut enable = true;
                let mut saw_flag = false;
                let mut saw_flag_after_minus = false;
                loop {
                    match self.peek() {
                        Some('i') => {
                            self.pos += 1;
                            next_flags.case_insensitive = enable;
                            saw_flag = true;
                            if !enable {
                                saw_flag_after_minus = true;
                            }
                        }
                        Some('s') => {
                            self.pos += 1;
                            next_flags.dot_all = enable;
                            saw_flag = true;
                            if !enable {
                                saw_flag_after_minus = true;
                            }
                        }
                        Some('m') => {
                            self.pos += 1;
                            next_flags.multiline = enable;
                            saw_flag = true;
                            if !enable {
                                saw_flag_after_minus = true;
                            }
                        }
                        Some('-') if enable => {
                            self.pos += 1;
                            enable = false;
                        }
                        Some(')') => {
                            if !saw_flag || (!enable && !saw_flag_after_minus) {
                                return Err(self.err("invalid inline flag group"));
                            }
                            self.pos += 1;
                            *flags = next_flags;
                            break Ok((RegexAst::Empty, false));
                        }
                        Some(':') => {
                            if !saw_flag || (!enable && !saw_flag_after_minus) {
                                return Err(self.err("missing flag before ':'"));
                            }
                            self.pos += 1;
                            let inner = self.parse_alt(next_flags)?;
                            if self.next() != Some(')') {
                                return Err(self.err("unclosed inline-flag group"));
                            }
                            break Ok((inner, true));
                        }
                        Some(other) => {
                            return Err(self.err(format!("unsupported group flag '(?{other}'")));
                        }
                        None => return Err(self.err("unclosed inline-flag group")),
                    }
                }
            }
        } else {
            let inner = self.parse_alt(*flags)?;
            if self.next() != Some(')') {
                return Err(self.err("unclosed '(' group"));
            }
            Ok((inner, true))
        };
        self.depth -= 1;
        result
    }

    fn parse_escape(&mut self, flags: RegexFlags) -> Result<RegexAst, AppError> {
        let Some(ch) = self.next() else {
            return Err(self.err("trailing backslash"));
        };
        let shorthand = match ch {
            'd' => Some(ShorthandClass::Digit),
            'D' => Some(ShorthandClass::NonDigit),
            'w' => Some(ShorthandClass::Word),
            'W' => Some(ShorthandClass::NonWord),
            's' => Some(ShorthandClass::Space),
            'S' => Some(ShorthandClass::NonSpace),
            _ => None,
        };
        if let Some(sh) = shorthand {
            return Ok(RegexAst::Class {
                negated: false,
                items: vec![ClassItem::Shorthand(sh)],
                ci: flags.case_insensitive,
            });
        }
        let literal = match ch {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            c if c.is_ascii_punctuation() => c,
            other => {
                return Err(self.err(format!("unsupported escape sequence '\\{other}'")));
            }
        };
        Ok(RegexAst::Char {
            ch: literal,
            ci: flags.case_insensitive,
        })
    }

    fn parse_class(&mut self, flags: RegexFlags) -> Result<RegexAst, AppError> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(ch) = self.peek() else {
                return Err(self.err("unclosed '[' character class"));
            };
            if ch == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let item = self.parse_class_atom()?;
            if self.peek() == Some('-')
                && self.chars.get(self.pos + 1).copied() != Some(']')
                && let ClassItem::Single(start_ch) = item
            {
                self.pos += 1; // consume '-'
                let end_item = self.parse_class_atom()?;
                let ClassItem::Single(end_ch) = end_item else {
                    return Err(self.err("invalid character class range endpoint"));
                };
                if start_ch > end_ch {
                    return Err(self.err(format!(
                        "character class range out of order: '{start_ch}-{end_ch}'"
                    )));
                }
                items.push(ClassItem::Range(start_ch, end_ch));
            } else {
                items.push(item);
            }
        }
        Ok(RegexAst::Class {
            negated,
            items,
            ci: flags.case_insensitive,
        })
    }

    fn parse_class_atom(&mut self) -> Result<ClassItem, AppError> {
        let Some(ch) = self.next() else {
            return Err(self.err("unclosed '[' character class"));
        };
        if ch != '\\' {
            return Ok(ClassItem::Single(ch));
        }
        let Some(esc) = self.next() else {
            return Err(self.err("trailing backslash inside character class"));
        };
        match esc {
            'd' => Ok(ClassItem::Shorthand(ShorthandClass::Digit)),
            'D' => Ok(ClassItem::Shorthand(ShorthandClass::NonDigit)),
            'w' => Ok(ClassItem::Shorthand(ShorthandClass::Word)),
            'W' => Ok(ClassItem::Shorthand(ShorthandClass::NonWord)),
            's' => Ok(ClassItem::Shorthand(ShorthandClass::Space)),
            'S' => Ok(ClassItem::Shorthand(ShorthandClass::NonSpace)),
            'n' => Ok(ClassItem::Single('\n')),
            'r' => Ok(ClassItem::Single('\r')),
            't' => Ok(ClassItem::Single('\t')),
            c if c.is_ascii_punctuation() => Ok(ClassItem::Single(c)),
            other => Err(self.err(format!(
                "unsupported escape sequence '\\{other}' in character class"
            ))),
        }
    }
}

enum NfaState {
    Match,
    Split(usize, usize),
    Char {
        ch: char,
        ci: bool,
        next: usize,
    },
    Any {
        dot_all: bool,
        next: usize,
    },
    Class {
        negated: bool,
        items: Vec<ClassItem>,
        ci: bool,
        next: usize,
    },
    AssertStart {
        multiline: bool,
        next: usize,
    },
    AssertEnd {
        multiline: bool,
        next: usize,
    },
}

struct CompiledRegex {
    states: Vec<NfaState>,
    start: usize,
}

impl CompiledRegex {
    fn compile(pattern: &str) -> Result<Self, AppError> {
        if pattern.len() > MAX_REGEX_PATTERN_LEN {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid regex: pattern exceeds {MAX_REGEX_PATTERN_LEN} bytes"),
            ));
        }
        let ast = RegexParser::new(pattern).parse()?;
        let mut states = Vec::new();
        let mut work = 0usize;
        let match_state = Self::push_state(&mut states, NfaState::Match)?;
        let start = Self::emit(&mut states, &mut work, &ast, match_state)?;
        Ok(Self { states, start })
    }

    fn consume_work(work: &mut usize) -> Result<(), AppError> {
        *work = work.saturating_add(1);
        if *work > MAX_REGEX_WORK {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "invalid regex: expansion work budget exceeded",
            ));
        }
        Ok(())
    }

    fn push_state(states: &mut Vec<NfaState>, state: NfaState) -> Result<usize, AppError> {
        if states.len() >= MAX_REGEX_STATES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "invalid regex: compiled state limit exceeded",
            ));
        }
        let idx = states.len();
        states.push(state);
        Ok(idx)
    }

    fn emit(
        states: &mut Vec<NfaState>,
        work: &mut usize,
        ast: &RegexAst,
        next_state: usize,
    ) -> Result<usize, AppError> {
        Self::consume_work(work)?;
        match ast {
            RegexAst::Empty => Ok(next_state),
            RegexAst::Char { ch, ci } => Self::push_state(
                states,
                NfaState::Char {
                    ch: *ch,
                    ci: *ci,
                    next: next_state,
                },
            ),
            RegexAst::Any { dot_all } => Self::push_state(
                states,
                NfaState::Any {
                    dot_all: *dot_all,
                    next: next_state,
                },
            ),
            RegexAst::Class { negated, items, ci } => Self::push_state(
                states,
                NfaState::Class {
                    negated: *negated,
                    items: items.clone(),
                    ci: *ci,
                    next: next_state,
                },
            ),
            RegexAst::AssertStart { multiline } => Self::push_state(
                states,
                NfaState::AssertStart {
                    multiline: *multiline,
                    next: next_state,
                },
            ),
            RegexAst::AssertEnd { multiline } => Self::push_state(
                states,
                NfaState::AssertEnd {
                    multiline: *multiline,
                    next: next_state,
                },
            ),
            RegexAst::Concat(nodes) => {
                let mut cur = next_state;
                for node in nodes.iter().rev() {
                    cur = Self::emit(states, work, node, cur)?;
                }
                Ok(cur)
            }
            RegexAst::Alt(branches) => {
                let Some((last, rest)) = branches.split_last() else {
                    return Ok(next_state);
                };
                let mut cur = Self::emit(states, work, last, next_state)?;
                for branch in rest.iter().rev() {
                    let branch_start = Self::emit(states, work, branch, next_state)?;
                    cur = Self::push_state(states, NfaState::Split(branch_start, cur))?;
                }
                Ok(cur)
            }
            RegexAst::Repeat { node, min, max } => {
                let mut cur = match max {
                    None => {
                        let split_idx = Self::push_state(states, NfaState::Split(0, next_state))?;
                        let body_start = Self::emit(states, work, node, split_idx)?;
                        states[split_idx] = NfaState::Split(body_start, next_state);
                        split_idx
                    }
                    Some(max_count) => {
                        let mut tail = next_state;
                        for _ in *min..*max_count {
                            Self::consume_work(work)?;
                            let body = Self::emit(states, work, node, tail)?;
                            tail = Self::push_state(states, NfaState::Split(body, tail))?;
                        }
                        tail
                    }
                };
                for _ in 0..*min {
                    Self::consume_work(work)?;
                    cur = Self::emit(states, work, node, cur)?;
                }
                Ok(cur)
            }
        }
    }

    fn is_match(&self, haystack: &str) -> bool {
        let chars: Vec<char> = haystack.chars().collect();
        let mut current = Vec::new();
        let mut next = Vec::new();
        let mut visited = vec![0u32; self.states.len()];
        let mut generation = 0u32;

        for pos in 0..=chars.len() {
            generation = generation.wrapping_add(1);
            if generation == 0 {
                visited.fill(0);
                generation = 1;
            }
            let mut active = Vec::new();
            let mut stack = std::mem::take(&mut current);
            stack.push(self.start);

            while let Some(state_idx) = stack.pop() {
                if visited[state_idx] == generation {
                    continue;
                }
                visited[state_idx] = generation;
                match &self.states[state_idx] {
                    NfaState::Match => return true,
                    NfaState::Split(a, b) => {
                        stack.push(*b);
                        stack.push(*a);
                    }
                    NfaState::AssertStart { multiline, next: n } => {
                        let at_start =
                            pos == 0 || (*multiline && pos > 0 && chars[pos - 1] == '\n');
                        if at_start {
                            stack.push(*n);
                        }
                    }
                    NfaState::AssertEnd { multiline, next: n } => {
                        let at_end = pos == chars.len() || (*multiline && chars[pos] == '\n');
                        if at_end {
                            stack.push(*n);
                        }
                    }
                    _ => active.push(state_idx),
                }
            }

            if pos == chars.len() {
                break;
            }
            let ch = chars[pos];
            next.clear();
            for state_idx in active {
                match &self.states[state_idx] {
                    NfaState::Char {
                        ch: target,
                        ci,
                        next: n,
                    } => {
                        let matched = if *ci {
                            char_eq_ci(ch, *target)
                        } else {
                            ch == *target
                        };
                        if matched {
                            next.push(*n);
                        }
                    }
                    NfaState::Any { dot_all, next: n } => {
                        if *dot_all || ch != '\n' {
                            next.push(*n);
                        }
                    }
                    NfaState::Class {
                        negated,
                        items,
                        ci,
                        next: n,
                    } => {
                        let any_hit = items.iter().any(|item| item.matches(ch, *ci));
                        if any_hit != *negated {
                            next.push(*n);
                        }
                    }
                    _ => {}
                }
            }
            std::mem::swap(&mut current, &mut next);
        }

        false
    }
}
