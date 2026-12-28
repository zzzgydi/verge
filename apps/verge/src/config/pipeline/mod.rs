//! Structured `pipeline.yaml` v1 configuration model, validation, verbatim YAML
//! round-tripping, and pinned-route step helpers.
//!
//! All serialized keys and enum tags strictly use `kebab-case`, with step
//! parameters nested under the `with:` namespace.

use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path},
};

use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::{AppError, ErrorCode, rule_identity_key};

pub mod compile;
pub mod redact;
pub mod schema;

#[cfg(test)]
mod tests;

pub use compile::{
    PipelineCompileOutput, PipelineWarning, apply_pipeline_to_value,
    apply_pipeline_to_value_with_root, canonical_full_rule_key, is_match_rule,
};
pub use redact::{
    AGENT_ALLOWED_PIPELINE_KEYS, DANGEROUS_AGENT_INBOUND_CONTROL_KEYS,
    PROTECTED_AGENT_NETWORK_KEYS, RESERVED_PIPELINE_KEYS, ensure_no_dangerous_inbound_keys_mutated,
    ensure_protected_network_keys_unchanged, raw_yaml_effective_target_key,
    redact_pipeline_config_for_mcp, redact_pipeline_for_mcp,
    restore_and_validate_pipeline_for_agent, restore_pipeline_placeholders,
    validate_agent_pipeline_update,
};
pub use schema::pipeline_json_schema;

pub const PIPELINE_SCHEMA_VERSION: u32 = 1;
pub const PIPELINE_STEP_LIMIT: usize = 64;
pub const PIPELINE_STEP_ID_LIMIT: usize = 64;
pub const PIPELINE_STEP_NAME_LIMIT: usize = 128;
pub const PIPELINE_KEY_LIMIT: usize = 128;
pub const PIPELINE_GROUP_NAME_LIMIT: usize = 128;
pub const PIPELINE_RAW_YAML_LIMIT: usize = 256 * 1024;
pub const PIPELINE_JS_CODE_LIMIT: usize = crate::script::SOURCE_LIMIT;
pub const PIPELINE_JS_FILE_PATH_LIMIT: usize = 256;

/// Reserved step ID exclusively used by Connections page Pin Route and MCP rule pinning.
pub const PINNED_ROUTES_STEP_ID: &str = "verge-pinned-routes";
pub const PINNED_ROUTES_STEP_NAME: &str = "Pinned Routes";

/// Reserved built-in proxy/policy names that cannot be used as custom proxy group names.
const RESERVED_GROUP_NAMES: [&str; 5] = ["DIRECT", "REJECT", "REJECT-DROP", "PASS", "COMPATIBLE"];

/// Top-level `pipeline.yaml` v1 document (`global-pipeline.yaml` or `<profile_id>/pipeline.yaml`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct PipelineConfig {
    pub version: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub steps: Vec<PipelineStep>,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            version: PIPELINE_SCHEMA_VERSION,
            steps: Vec::new(),
        }
    }
}

/// Behavior when a step references a missing target (e.g., proxy group).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnMissing {
    #[default]
    Error,
    Warn,
}

impl OnMissing {
    pub fn is_default(&self) -> bool {
        matches!(self, Self::Error)
    }
}

/// One deterministic transformation step inside `pipeline.yaml`.
///
/// Serializes as `{ id, name, enabled, [on-missing], op, with }`. Because
/// `PipelineOp` is adjacently tagged (`tag = "op", content = "with"`), unknown
/// top-level step keys are automatically rejected during deserialization.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PipelineStep {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "OnMissing::is_default")]
    pub on_missing: OnMissing,
    #[serde(flatten)]
    pub op: PipelineOp,
}

/// Supported Mihomo proxy group types for `upsert-group`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProxyGroupType {
    Select,
    UrlTest,
    Fallback,
    LoadBalance,
    Relay,
    Smart,
}

impl ProxyGroupType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::UrlTest => "url-test",
            Self::Fallback => "fallback",
            Self::LoadBalance => "load-balance",
            Self::Relay => "relay",
            Self::Smart => "smart",
        }
    }

    pub fn supports_health_check(self) -> bool {
        matches!(
            self,
            Self::UrlTest | Self::Fallback | Self::LoadBalance | Self::Smart
        )
    }
}

/// Phase-1 orthogonal `kebab-case` pipeline operations.
///
/// Phase 2 extends this enum with `ProxyNode` (`proxy-node`) and
/// `ChainProvider` (`chain-provider`) using the same `op` + `with` layout.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "with", rename_all = "kebab-case")]
pub enum PipelineOp {
    UpsertGroup(UpsertGroupOp),
    FilterGroup(FilterGroupOp),
    PrependRules(PrependRulesOp),
    AppendRules(AppendRulesOp),
    RemoveRules(RemoveRulesOp),
    RawYaml(RawYamlOp),
    Js(JsOp),
}

impl PipelineOp {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::UpsertGroup(_) => "upsert-group",
            Self::FilterGroup(_) => "filter-group",
            Self::PrependRules(_) => "prepend-rules",
            Self::AppendRules(_) => "append-rules",
            Self::RemoveRules(_) => "remove-rules",
            Self::RawYaml(_) => "raw-yaml",
            Self::Js(_) => "js",
        }
    }

    pub fn validate(&self) -> Result<(), AppError> {
        match self {
            Self::UpsertGroup(op) => op.validate(),
            Self::FilterGroup(op) => op.validate(),
            Self::PrependRules(op) => op.validate(),
            Self::AppendRules(op) => op.validate(),
            Self::RemoveRules(op) => op.validate(),
            Self::RawYaml(op) => op.validate(),
            Self::Js(op) => op.validate(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct UpsertGroupOp {
    pub group: String,
    #[serde(rename = "type")]
    pub r#type: ProxyGroupType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxies: Option<Vec<String>>,
    #[serde(rename = "use", default, skip_serializing_if = "Option::is_none")]
    pub use_providers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<u64>,
}

impl UpsertGroupOp {
    pub fn validate(&self) -> Result<(), AppError> {
        validate_group_name(&self.group)?;
        if !self.r#type.supports_health_check() && (self.url.is_some() || self.interval.is_some()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "upsert-group '{}' of type '{}' cannot specify health-check fields ('url' or 'interval')",
                    self.group,
                    self.r#type.as_str()
                ),
            ));
        }
        if let Some(interval) = self.interval
            && interval == 0
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "upsert-group '{}' interval must be greater than 0",
                    self.group
                ),
            ));
        }
        if let Some(url) = &self.url
            && url.chars().any(|ch| ch.is_control())
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "upsert-group '{}' url cannot contain control characters",
                    self.group
                ),
            ));
        }
        if let Some(proxies) = &self.proxies {
            validate_member_list("upsert-group", &self.group, "proxies", proxies)?;
        }
        if let Some(providers) = &self.use_providers {
            validate_member_list("upsert-group", &self.group, "use", providers)?;
        }
        if let Some(pattern) = &self.include_regex
            && !pattern.is_empty()
        {
            compile::validate_regex(pattern)?;
        }
        if let Some(pattern) = &self.exclude_regex
            && !pattern.is_empty()
        {
            compile::validate_regex(pattern)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct FilterGroupOp {
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<Vec<String>>,
}

impl FilterGroupOp {
    pub fn validate(&self) -> Result<(), AppError> {
        validate_group_name(&self.group)?;
        if self.include_regex.is_none()
            && self.exclude_regex.is_none()
            && self.add.is_none()
            && self.remove.is_none()
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "filter-group '{}' must specify at least one of include-regex, exclude-regex, add, or remove",
                    self.group
                ),
            ));
        }
        if let Some(pattern) = &self.include_regex {
            if pattern.is_empty() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "filter-group '{}' include-regex cannot be empty",
                        self.group
                    ),
                ));
            }
            compile::validate_regex(pattern)?;
        }
        if let Some(pattern) = &self.exclude_regex {
            if pattern.is_empty() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "filter-group '{}' exclude-regex cannot be empty",
                        self.group
                    ),
                ));
            }
            compile::validate_regex(pattern)?;
        }
        if let Some(add) = &self.add {
            validate_member_list("filter-group", &self.group, "add", add)?;
        }
        if let Some(remove) = &self.remove {
            validate_member_list("filter-group", &self.group, "remove", remove)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct PrependRulesOp {
    pub rules: Vec<String>,
}

impl PrependRulesOp {
    pub fn validate(&self) -> Result<(), AppError> {
        for rule in &self.rules {
            validate_clash_rule_entry("prepend-rules.rules", rule)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AppendRulesOp {
    pub rules: Vec<String>,
}

impl AppendRulesOp {
    pub fn validate(&self) -> Result<(), AppError> {
        for rule in &self.rules {
            validate_clash_rule_entry("append-rules.rules", rule)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct RemoveRulesOp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_remove_match: bool,
}

impl RemoveRulesOp {
    pub fn validate(&self) -> Result<(), AppError> {
        let has_rules = self.rules.as_ref().is_some_and(|list| !list.is_empty());
        let has_contains = self.contains.as_ref().is_some_and(|list| !list.is_empty());
        if !has_rules && !has_contains {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "remove-rules must specify at least one non-empty entry in 'rules' or 'contains'",
            ));
        }
        if let Some(rules) = &self.rules {
            for rule in rules {
                validate_clash_rule_entry("remove-rules.rules", rule)?;
            }
        }
        if let Some(contains) = &self.contains {
            for needle in contains {
                if needle.is_empty() || needle.chars().any(|ch| ch.is_control()) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "remove-rules.contains entries must be non-empty single-line strings",
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct RawYamlOp {
    pub yaml: String,
}

impl RawYamlOp {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.yaml.len() > PIPELINE_RAW_YAML_LIMIT {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("raw-yaml exceeds {} bytes", PIPELINE_RAW_YAML_LIMIT),
            ));
        }
        let Some(mapping) = parse_raw_yaml_mapping(&self.yaml)? else {
            return Ok(());
        };
        for (raw_key, val) in mapping {
            let Some(key) = raw_key.as_str() else {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "invalid raw-yaml: top-level keys must be strings",
                ));
            };
            validate_pipeline_top_level_key(key)?;
            match key {
                "rules" | "prepend-rules" | "append-rules" => {
                    validate_raw_yaml_rule_sequence(key, &val)?;
                }
                "prepend-proxies"
                | "append-proxies"
                | "prepend-proxy-groups"
                | "append-proxy-groups"
                    if !val.is_null() && !val.is_sequence() =>
                {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("invalid raw-yaml: '{key}' must be a sequence"),
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct JsOp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl JsOp {
    pub fn validate(&self) -> Result<(), AppError> {
        match (&self.code, &self.file) {
            (Some(_), Some(_)) => Err(AppError::new(
                ErrorCode::ValidationFailed,
                "js step must specify either 'code' or 'file', not both",
            )),
            (None, None) => Err(AppError::new(
                ErrorCode::ValidationFailed,
                "js step must specify either 'code' or 'file'",
            )),
            (Some(code), None) => {
                if code.trim().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "js step 'code' must not be empty",
                    ));
                }
                if code.len() > PIPELINE_JS_CODE_LIMIT {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        "js step 'code' exceeds 256 KiB",
                    ));
                }
                Ok(())
            }
            (None, Some(file)) => validate_safe_relative_js_path(file),
        }
    }
}

impl PipelineConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.version != PIPELINE_SCHEMA_VERSION {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "unsupported pipeline.yaml version {} (expected {})",
                    self.version, PIPELINE_SCHEMA_VERSION
                ),
            ));
        }
        if self.steps.len() > PIPELINE_STEP_LIMIT {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("pipeline allows at most {PIPELINE_STEP_LIMIT} steps"),
            ));
        }
        let mut seen_ids = HashSet::with_capacity(self.steps.len());
        for step in &self.steps {
            validate_step(step)?;
            if !seen_ids.insert(step.id.as_str()) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("duplicate pipeline step id '{}'", step.id),
                ));
            }
        }
        Ok(())
    }
}

/// Parse a `pipeline.yaml` v1 document.
///
/// Empty or comment-only YAML returns `PipelineConfig::default()` (`version: 1, steps: []`).
pub fn parse_pipeline_yaml(raw: &str) -> Result<PipelineConfig, AppError> {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    if cleaned.trim().is_empty() {
        return Ok(PipelineConfig::default());
    }
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid pipeline.yaml: {error}"),
        )
    })?;
    if value.is_null() {
        return Ok(PipelineConfig::default());
    }
    let Some(root_map) = value.as_mapping() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "invalid pipeline.yaml: root must be a YAML mapping",
        ));
    };
    if let Some(steps_val) = root_map.get(serde_yaml::Value::String("steps".into()))
        && let Some(steps_seq) = steps_val.as_sequence()
    {
        const ALLOWED_STEP_KEYS: [&str; 6] = ["id", "name", "enabled", "on-missing", "op", "with"];
        for (idx, step_val) in steps_seq.iter().enumerate() {
            if let Some(step_map) = step_val.as_mapping() {
                for raw_key in step_map.keys() {
                    let Some(key) = raw_key.as_str() else {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!("invalid pipeline.yaml: step[{idx}] keys must be strings"),
                        ));
                    };
                    if !ALLOWED_STEP_KEYS.contains(&key) {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!("invalid pipeline.yaml: unknown field '{key}' in step[{idx}]"),
                        ));
                    }
                }
            }
        }
    }
    let config: PipelineConfig = serde_yaml::from_value(value).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid pipeline.yaml: {error}"),
        )
    })?;
    config.validate()?;
    Ok(config)
}

/// Serialize a validated `PipelineConfig` to clean `kebab-case` YAML, preserving
/// multiline `raw-yaml` block strings and their `# comments` verbatim.
pub fn serialize_pipeline_yaml(config: &PipelineConfig) -> Result<String, AppError> {
    config.validate()?;
    serde_yaml::to_string(config).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize pipeline.yaml: {error}"),
        )
    })
}

/// Insert a new step or update an existing step by `id` in place.
///
/// Returns `Ok(true)` when a new step was inserted, or `Ok(false)` when an
/// existing step was updated. Enforces reserved `verge-pinned-routes` guards
/// and leaves `config` unchanged on error.
pub fn upsert_pipeline_step(
    config: &mut PipelineConfig,
    step: PipelineStep,
    position: Option<usize>,
) -> Result<bool, AppError> {
    validate_step(&step)?;
    let mut candidate = config.clone();
    let inserted = if let Some(existing_index) = candidate
        .steps
        .iter()
        .position(|existing| existing.id == step.id)
    {
        candidate.steps[existing_index] = step;
        if let Some(target_index) = position {
            if target_index >= candidate.steps.len() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "pipeline step position {target_index} out of bounds for {} steps",
                        candidate.steps.len()
                    ),
                ));
            }
            let moved = candidate.steps.remove(existing_index);
            candidate.steps.insert(target_index, moved);
        }
        false
    } else {
        if candidate.steps.len() >= PIPELINE_STEP_LIMIT {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("pipeline allows at most {PIPELINE_STEP_LIMIT} steps"),
            ));
        }
        match position {
            Some(target_index) => {
                if target_index > candidate.steps.len() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "pipeline step position {target_index} out of bounds for {} steps",
                            candidate.steps.len()
                        ),
                    ));
                }
                candidate.steps.insert(target_index, step);
            }
            None => candidate.steps.push(step),
        }
        true
    };
    candidate.validate()?;
    *config = candidate;
    Ok(inserted)
}

/// Remove a step by `id`. Returns `Ok(true)` if removed, `Ok(false)` if not found.
pub fn remove_pipeline_step(config: &mut PipelineConfig, step_id: &str) -> Result<bool, AppError> {
    validate_step_id(step_id)?;
    let before = config.steps.len();
    config.steps.retain(|step| step.id != step_id);
    Ok(config.steps.len() != before)
}

/// Reorder pipeline steps according to `ordered_ids`, which must be an exact
/// permutation of all existing step IDs.
pub fn reorder_pipeline_steps(
    config: &mut PipelineConfig,
    ordered_ids: &[String],
) -> Result<(), AppError> {
    if ordered_ids.len() != config.steps.len() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "reorder requires all {} step ids, got {}",
                config.steps.len(),
                ordered_ids.len()
            ),
        ));
    }
    let mut by_id: HashMap<String, PipelineStep> = HashMap::with_capacity(config.steps.len());
    for step in &config.steps {
        by_id.insert(step.id.clone(), step.clone());
    }
    let mut reordered = Vec::with_capacity(config.steps.len());
    let mut seen = HashSet::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        if !seen.insert(id.as_str()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate step id '{id}' in reorder request"),
            ));
        }
        let Some(step) = by_id.remove(id) else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                format!("pipeline step id '{id}' not found"),
            ));
        };
        reordered.push(step);
    }
    config.steps = reordered;
    config.validate()?;
    Ok(())
}

/// Insert or replace a pinned routing rule inside the reserved
/// `id: "verge-pinned-routes"` (`op: prepend-rules`) step.
///
/// Deduplicates by `(RULE_TYPE, normalized_pattern)` so re-pinning the same
/// domain or CIDR to a new target replaces the previous pinned target and places
/// the new rule at index `0` of `verge-pinned-routes`.
///
/// Returns `Ok(true)` if the pipeline changed, or `Ok(false)` if the exact rule
/// was already at the top of `verge-pinned-routes` with no duplicates.
pub fn upsert_pinned_rule_in_pipeline(
    config: &mut PipelineConfig,
    rule: &str,
) -> Result<bool, AppError> {
    let normalized_rule = rule.trim();
    validate_clash_rule_entry("pinned rule", normalized_rule)?;
    let identity = rule_identity_key(normalized_rule).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "pinned rule must follow TYPE,PATTERN,TARGET format",
        )
    })?;

    if let Some(step) = config
        .steps
        .iter_mut()
        .find(|step| step.id == PINNED_ROUTES_STEP_ID)
    {
        let PipelineOp::PrependRules(op) = &mut step.op else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("reserved step '{PINNED_ROUTES_STEP_ID}' must use op 'prepend-rules'"),
            ));
        };
        let already_top_and_unique = step.enabled
            && op.rules.first().map(String::as_str) == Some(normalized_rule)
            && op
                .rules
                .iter()
                .skip(1)
                .all(|existing| rule_identity_key(existing).as_ref() != Some(&identity));
        if already_top_and_unique {
            return Ok(false);
        }
        op.rules
            .retain(|existing| rule_identity_key(existing).as_ref() != Some(&identity));
        op.rules.insert(0, normalized_rule.to_owned());
        step.enabled = true;
        config.validate()?;
        return Ok(true);
    }

    if config.steps.len() >= PIPELINE_STEP_LIMIT {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("pipeline allows at most {PIPELINE_STEP_LIMIT} steps"),
        ));
    }
    config.steps.push(PipelineStep {
        id: PINNED_ROUTES_STEP_ID.to_owned(),
        name: PINNED_ROUTES_STEP_NAME.to_owned(),
        enabled: true,
        on_missing: OnMissing::Error,
        op: PipelineOp::PrependRules(PrependRulesOp {
            rules: vec![normalized_rule.to_owned()],
        }),
    });
    config.validate()?;
    Ok(true)
}

/// Remove any rule matching `(RULE_TYPE, normalized_pattern)` from the reserved
/// `id: "verge-pinned-routes"` step. Removes the step itself if its rule list
/// becomes empty.
///
/// Returns `Ok(true)` if at least one rule was removed, `Ok(false)` otherwise.
pub fn remove_pinned_rule_from_pipeline(
    config: &mut PipelineConfig,
    rule: &str,
) -> Result<bool, AppError> {
    let normalized_rule = rule.trim();
    validate_clash_rule_entry("pinned rule", normalized_rule)?;
    let identity = rule_identity_key(normalized_rule).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "pinned rule must follow TYPE,PATTERN,TARGET format",
        )
    })?;

    let Some(step_index) = config
        .steps
        .iter()
        .position(|step| step.id == PINNED_ROUTES_STEP_ID)
    else {
        return Ok(false);
    };

    let (removed, became_empty) = {
        let step = &mut config.steps[step_index];
        let PipelineOp::PrependRules(op) = &mut step.op else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("reserved step '{PINNED_ROUTES_STEP_ID}' must use op 'prepend-rules'"),
            ));
        };
        let before = op.rules.len();
        op.rules
            .retain(|existing| rule_identity_key(existing).as_ref() != Some(&identity));
        (op.rules.len() != before, op.rules.is_empty())
    };

    if !removed {
        return Ok(false);
    }
    if became_empty {
        config.steps.remove(step_index);
    }
    config.validate()?;
    Ok(true)
}

pub fn validate_step_id(id: &str) -> Result<(), AppError> {
    let valid = !id.is_empty()
        && id.len() <= PIPELINE_STEP_ID_LIMIT
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if !valid {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "pipeline step id must be 1..={PIPELINE_STEP_ID_LIMIT} ASCII characters ([A-Za-z0-9_-])"
            ),
        ));
    }
    Ok(())
}

pub fn validate_safe_relative_js_path(path: &str) -> Result<(), AppError> {
    if path.is_empty() || path.len() > PIPELINE_JS_FILE_PATH_LIMIT {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("js step 'file' must be 1..={PIPELINE_JS_FILE_PATH_LIMIT} bytes relative path"),
        ));
    }
    if path.trim() != path
        || path.chars().any(|ch| ch.is_control())
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains('\\')
        || path.contains("//")
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "js step 'file' must be a clean relative path without leading slashes or backslashes",
        ));
    }
    // Reject Windows drive-letter prefixes (e.g. "C:foo.js") on all platforms.
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "js step 'file' must be a relative path without a drive prefix",
        ));
    }
    let mut component_count = 0usize;
    for component in Path::new(path).components() {
        match component {
            Component::Normal(segment) if !segment.is_empty() => {
                component_count += 1;
            }
            _ => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "js step 'file' must not contain '.', '..', or absolute path components",
                ));
            }
        }
    }
    if component_count == 0 {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "js step 'file' must contain at least one path segment",
        ));
    }
    Ok(())
}

pub fn validate_clash_rule_entry(field: &str, rule: &str) -> Result<(), AppError> {
    if rule.chars().any(|ch| ch.is_control()) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{field} entry cannot contain control characters"),
        ));
    }
    if rule_identity_key(rule).is_none() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "invalid {field} entry '{rule}': must follow Clash rule syntax (e.g. DOMAIN,example.com,DIRECT)"
            ),
        ));
    }
    Ok(())
}

pub fn validate_pipeline_top_level_key(key: &str) -> Result<(), AppError> {
    let valid = !key.is_empty()
        && key.len() <= PIPELINE_KEY_LIMIT
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if !valid {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "pipeline raw-yaml key must contain only ASCII letters, numbers, '-' or '_'",
        ));
    }
    if RESERVED_PIPELINE_KEYS.contains(&key) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("pipeline key '{key}' is reserved for runtime injection"),
        ));
    }
    Ok(())
}

pub(crate) fn parse_raw_yaml_mapping(yaml: &str) -> Result<Option<serde_yaml::Mapping>, AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    if cleaned.trim().is_empty() {
        return Ok(None);
    }
    let value: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid raw-yaml: {error}"),
        )
    })?;
    if value.is_null() {
        return Ok(None);
    }
    let serde_yaml::Value::Mapping(mapping) = value else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "invalid raw-yaml: root must be a YAML mapping",
        ));
    };
    if mapping.is_empty() {
        return Ok(None);
    }
    Ok(Some(mapping))
}

fn validate_step(step: &PipelineStep) -> Result<(), AppError> {
    validate_step_id(&step.id)?;
    let trimmed_name = step.name.trim();
    if trimmed_name.is_empty()
        || trimmed_name.chars().count() > PIPELINE_STEP_NAME_LIMIT
        || step.name.chars().any(|ch| ch.is_control())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "pipeline step '{}' name must be 1..={PIPELINE_STEP_NAME_LIMIT} non-control characters",
                step.id
            ),
        ));
    }
    if step.id == PINNED_ROUTES_STEP_ID && !matches!(step.op, PipelineOp::PrependRules(_)) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("reserved step '{PINNED_ROUTES_STEP_ID}' must use op 'prepend-rules'"),
        ));
    }
    step.op.validate()
}

fn validate_group_name(group: &str) -> Result<(), AppError> {
    let trimmed = group.trim();
    if trimmed.is_empty()
        || trimmed != group
        || group.chars().count() > PIPELINE_GROUP_NAME_LIMIT
        || group.chars().any(|ch| ch.is_control())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "proxy group name must be a non-empty single-line string without leading/trailing whitespace",
        ));
    }
    if RESERVED_GROUP_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(group))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("proxy group name '{group}' is reserved"),
        ));
    }
    Ok(())
}

fn validate_member_list(
    op_name: &str,
    group: &str,
    field: &str,
    items: &[String],
) -> Result<(), AppError> {
    for item in items {
        if item.trim().is_empty() || item.chars().any(|ch| ch.is_control()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "{op_name} '{group}' field '{field}' cannot contain empty or control-character entries"
                ),
            ));
        }
    }
    Ok(())
}

fn validate_raw_yaml_rule_sequence(field: &str, val: &serde_yaml::Value) -> Result<(), AppError> {
    if val.is_null() {
        return Ok(());
    }
    let serde_yaml::Value::Sequence(items) = val else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid raw-yaml: '{field}' must be a sequence of rule strings"),
        ));
    };
    for item in items {
        let Some(rule_str) = item.as_str() else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("invalid raw-yaml: '{field}' entries must be rule strings"),
            ));
        };
        validate_clash_rule_entry(&format!("raw-yaml.{field}"), rule_str)?;
    }
    Ok(())
}

fn default_true() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}
