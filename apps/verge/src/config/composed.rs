use std::{collections::HashSet, fs, io, path::Path};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::config::{
    DataPaths, FileProfileStore, NodeStore, Profile, ProfileSource, UpdatePolicy,
    atomic_write_private, pipeline::RESERVED_GROUP_NAMES, storage_error,
};
use crate::domain::{AppError, ErrorCode, ProfileId};

pub use crate::domain::{
    ComposedDynamicSource, ComposedFixedNode, ComposedGroupSpec, ComposedRecipe, ComposedRuleSuite,
};

const DEFAULT_GROUP_URL: &str = "https://www.gstatic.com/generate_204";
const DEFAULT_GROUP_INTERVAL: u64 = 300;
const DEFAULT_SELECT_GROUP: &str = "Proxy";

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ComposedYamlOutput {
    pub yaml: String,
    pub fixed_count: usize,
    pub dynamic_count: usize,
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

fn private_proxy_rules() -> Vec<String> {
    vec![
        "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve".to_owned(),
        "IP-CIDR,172.16.0.0/12,DIRECT,no-resolve".to_owned(),
        "IP-CIDR,192.168.0.0/16,DIRECT,no-resolve".to_owned(),
        "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve".to_owned(),
        "DOMAIN-SUFFIX,local,DIRECT".to_owned(),
    ]
}

fn build_rules(
    recipe: &ComposedRecipe,
    primary_group: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>, AppError> {
    let preset = recipe.rule_suite.preset.trim().to_ascii_lowercase();
    let preset = if preset.is_empty() {
        "cn_direct_global_proxy".to_owned()
    } else {
        preset
    };
    let mut rules = match preset.as_str() {
        "cn_direct_global_proxy" => {
            let mut rules = private_proxy_rules();
            rules.push("DOMAIN-SUFFIX,cn,DIRECT".to_owned());
            rules
        }
        "ai_dev_proxy" => {
            let mut rules = private_proxy_rules();
            rules.push("DOMAIN-SUFFIX,cn,DIRECT".to_owned());
            rules.push(format!("DOMAIN-SUFFIX,openai.com,{primary_group}"));
            rules.push(format!("DOMAIN-SUFFIX,oaistatic.com,{primary_group}"));
            rules.push(format!("DOMAIN-SUFFIX,oaiusercontent.com,{primary_group}"));
            rules.push(format!("DOMAIN-SUFFIX,chatgpt.com,{primary_group}"));
            rules.push(format!("DOMAIN-SUFFIX,anthropic.com,{primary_group}"));
            rules.push(format!("DOMAIN-SUFFIX,claude.ai,{primary_group}"));
            rules
        }
        "minimal_direct_proxy" => private_proxy_rules(),
        other => {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "unknown composed rule_suite preset '{other}'; expected 'cn_direct_global_proxy', 'ai_dev_proxy', or 'minimal_direct_proxy'"
                ),
            ));
        }
    };

    for raw in &recipe.rule_suite.custom_rules {
        let rule = raw.trim();
        if rule.is_empty() {
            continue;
        }
        if rule
            .split_once(',')
            .is_some_and(|(kind, _)| kind.trim().eq_ignore_ascii_case("MATCH"))
        {
            push_warning(
                warnings,
                "custom rule starting with MATCH was ignored; composed rules always append one trailing MATCH",
            );
            continue;
        }
        rules.push(rule.to_owned());
    }
    rules.push(format!("MATCH,{primary_group}"));
    Ok(rules)
}

fn default_groups() -> Vec<ComposedGroupSpec> {
    vec![
        ComposedGroupSpec {
            name: DEFAULT_SELECT_GROUP.to_owned(),
            group_type: "select".to_owned(),
            include_buckets: vec!["dynamic".to_owned(), "fixed".to_owned()],
            url: None,
            interval: None,
        },
        ComposedGroupSpec {
            name: "Auto".to_owned(),
            group_type: "url-test".to_owned(),
            include_buckets: vec!["dynamic".to_owned()],
            url: Some(DEFAULT_GROUP_URL.to_owned()),
            interval: Some(DEFAULT_GROUP_INTERVAL),
        },
    ]
}

fn allocate_unique_name(base: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.to_owned()) {
        return base.to_owned();
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base} ({suffix})");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

struct ResolvedGroupSpec {
    name: String,
    group_type: String,
    include_buckets: Vec<String>,
    url: Option<String>,
    interval: Option<u64>,
}

fn resolve_group_specs(recipe: &ComposedRecipe) -> Result<Vec<ResolvedGroupSpec>, AppError> {
    let specs = if recipe.groups.is_empty() {
        default_groups()
    } else {
        recipe.groups.clone()
    };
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
        if RESERVED_GROUP_NAMES
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(&name))
        {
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
            include_buckets: spec.include_buckets,
            url: spec.url,
            interval: spec.interval,
        });
    }
    Ok(resolved)
}

fn build_proxy_groups(
    specs: &[ResolvedGroupSpec],
    fixed_names: &[String],
    dynamic_names: &[String],
    warnings: &mut Vec<String>,
) -> (Vec<Value>, String) {
    let mut groups = Vec::with_capacity(specs.len());
    let mut first_group: Option<String> = None;
    for spec in specs {
        let name = &spec.name;
        let group_type = &spec.group_type;

        let mut members: Vec<String> = Vec::new();
        let mut seen_members = HashSet::new();
        for bucket in &spec.include_buckets {
            let bucket = bucket.trim().to_ascii_lowercase();
            match bucket.as_str() {
                "dynamic" => {
                    for proxy_name in dynamic_names {
                        if seen_members.insert(proxy_name.clone()) {
                            members.push(proxy_name.clone());
                        }
                    }
                }
                "fixed" => {
                    for proxy_name in fixed_names {
                        if seen_members.insert(proxy_name.clone()) {
                            members.push(proxy_name.clone());
                        }
                    }
                }
                "" => {}
                other => push_warning(
                    warnings,
                    format!("proxy group '{name}' ignored unknown bucket '{other}'"),
                ),
            }
        }
        if members.is_empty() {
            push_warning(
                warnings,
                format!("proxy group '{name}' had no matching nodes; appended DIRECT"),
            );
            members.push("DIRECT".to_owned());
        }

        let mut group = Mapping::new();
        group.insert(yaml_key("name"), Value::String(name.clone()));
        group.insert(yaml_key("type"), Value::String(group_type.clone()));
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
        if first_group.is_none() {
            first_group = Some(name.clone());
        }
        groups.push(Value::Mapping(group));
    }
    (groups, first_group.unwrap_or_else(|| "DIRECT".to_owned()))
}

fn read_dynamic_proxies(
    store: &FileProfileStore,
    source: &ComposedDynamicSource,
    warnings: &mut Vec<String>,
) -> Result<Vec<serde_yaml::Mapping>, AppError> {
    let raw_profile_id = source.profile_id.trim();
    let profile_id = match ProfileId::parse(raw_profile_id) {
        Ok(id) => id,
        Err(_) => {
            push_warning(
                warnings,
                format!(
                    "dynamic source ignored invalid profile_id '{}'",
                    source.profile_id
                ),
            );
            return Ok(Vec::new());
        }
    };
    let Some(profile) = store.list().iter().find(|profile| profile.id == profile_id) else {
        push_warning(
            warnings,
            format!(
                "dynamic source profile '{}' not found; skipped",
                profile_id.as_str()
            ),
        );
        return Ok(Vec::new());
    };
    if profile.is_composed() {
        push_warning(
            warnings,
            format!(
                "dynamic source profile '{}' is composed; recursive composed expansion is not supported and the source was skipped",
                profile_id.as_str()
            ),
        );
        return Ok(Vec::new());
    }
    let yaml = match store.yaml(&profile_id) {
        Ok(yaml) => yaml,
        Err(error) => {
            push_warning(
                warnings,
                format!(
                    "dynamic source profile '{}' could not be read: {}",
                    profile_id.as_str(),
                    error.message
                ),
            );
            return Ok(Vec::new());
        }
    };
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(&yaml);
    let root: Value = match serde_yaml::from_str(cleaned) {
        Ok(root) => root,
        Err(error) => {
            push_warning(
                warnings,
                format!(
                    "dynamic source profile '{}' has invalid YAML: {error}",
                    profile_id.as_str()
                ),
            );
            return Ok(Vec::new());
        }
    };
    let Some(proxies) = root.get("proxies").and_then(Value::as_sequence) else {
        return Ok(Vec::new());
    };

    let include = match source
        .include_regex
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(pattern) => match NameRegex::compile(pattern) {
            Ok(regex) => Some(regex),
            Err(error) => {
                push_warning(
                    warnings,
                    format!(
                        "dynamic source '{}' has invalid include_regex: {error}; include filter ignored",
                        profile_id.as_str()
                    ),
                );
                None
            }
        },
        None => None,
    };
    let exclude = match source
        .exclude_regex
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(pattern) => match NameRegex::compile(pattern) {
            Ok(regex) => Some(regex),
            Err(error) => {
                push_warning(
                    warnings,
                    format!(
                        "dynamic source '{}' has invalid exclude_regex: {error}; exclude filter ignored",
                        profile_id.as_str()
                    ),
                );
                None
            }
        },
        None => None,
    };
    let protocols: Vec<String> = source
        .protocols
        .iter()
        .map(|protocol| protocol.trim().to_ascii_lowercase())
        .filter(|protocol| !protocol.is_empty())
        .collect();

    let mut matched = Vec::new();
    for item in proxies {
        let Some(mapping) = item.as_mapping() else {
            continue;
        };
        let Some(name) = map_get_str(mapping, "name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        if let Some(regex) = &include
            && !regex.is_match(name)
        {
            continue;
        }
        if let Some(regex) = &exclude
            && regex.is_match(name)
        {
            continue;
        }
        if !protocols.is_empty() {
            let protocol = map_get_str(mapping, "type")
                .map(|kind| kind.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if !protocols.iter().any(|wanted| wanted == &protocol) {
                continue;
            }
        }
        matched.push(mapping.clone());
    }
    Ok(matched)
}

pub fn compose_profile_yaml(
    recipe: &ComposedRecipe,
    nodes: &NodeStore,
    store: &FileProfileStore,
) -> Result<ComposedYamlOutput, AppError> {
    let resolved_groups = resolve_group_specs(recipe)?;
    let mut warnings = Vec::new();
    let mut missing_node_ids = Vec::new();
    let mut used_names: HashSet<String> = RESERVED_GROUP_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    for group in &resolved_groups {
        used_names.insert(group.name.clone());
    }
    let mut proxies = Vec::new();
    let mut fixed_names = Vec::new();
    let mut dynamic_names = Vec::new();

    for fixed in &recipe.fixed_nodes {
        let Some(record) = nodes.get(fixed.node_id.trim()) else {
            if !missing_node_ids.iter().any(|id| id == &fixed.node_id) {
                missing_node_ids.push(fixed.node_id.clone());
            }
            push_warning(
                &mut warnings,
                format!(
                    "fixed node '{}' was not found in the node pool; skipped",
                    fixed.node_id
                ),
            );
            continue;
        };
        let Some(mapping) = record.proxy.as_mapping() else {
            push_warning(
                &mut warnings,
                format!(
                    "fixed node '{}' has no valid proxy mapping; skipped",
                    fixed.node_id
                ),
            );
            continue;
        };
        let mut copied = mapping.clone();
        let base_name = fixed
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| record.effective_name());
        if base_name.trim().is_empty() {
            push_warning(
                &mut warnings,
                format!("fixed node '{}' has no usable name; skipped", fixed.node_id),
            );
            continue;
        }
        let proxy_name = allocate_unique_name(base_name.trim(), &mut used_names);
        copied.insert(yaml_key("name"), Value::String(proxy_name.clone()));
        fixed_names.push(proxy_name);
        proxies.push(Value::Mapping(copied));
    }

    for source in &recipe.dynamic_sources {
        for mut copied in read_dynamic_proxies(store, source, &mut warnings)? {
            let Some(base_name) = map_get_str(&copied, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
            else {
                continue;
            };
            let proxy_name = allocate_unique_name(&base_name, &mut used_names);
            copied.insert(yaml_key("name"), Value::String(proxy_name.clone()));
            dynamic_names.push(proxy_name);
            proxies.push(Value::Mapping(copied));
        }
    }

    let (groups, primary_group) = build_proxy_groups(
        &resolved_groups,
        &fixed_names,
        &dynamic_names,
        &mut warnings,
    );
    let rules = build_rules(recipe, &primary_group, &mut warnings)?;

    let mut root = Mapping::new();
    root.insert(yaml_key("mode"), Value::String("rule".to_owned()));
    root.insert(yaml_key("proxies"), Value::Sequence(proxies));
    root.insert(yaml_key("proxy-groups"), Value::Sequence(groups));
    root.insert(
        yaml_key("rules"),
        Value::Sequence(rules.into_iter().map(Value::String).collect()),
    );
    debug_assert!(!root.contains_key(yaml_key("dns")));
    let yaml = serde_yaml::to_string(&Value::Mapping(root))
        .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;

    Ok(ComposedYamlOutput {
        yaml,
        fixed_count: fixed_names.len(),
        dynamic_count: dynamic_names.len(),
        missing_node_ids,
        warnings,
    })
}

fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, AppError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_error(error)),
    }
}

fn restore_optional_bytes(path: &Path, bytes: Option<&[u8]>) -> Result<(), AppError> {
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

/// Complete pre-mutation snapshot for transactional rollback of an existing
/// Composed profile overwrite or regenerate.
#[derive(Clone, Debug)]
pub struct ComposedProfileSnapshot {
    pub profile: Profile,
    pub source_bytes: Option<Vec<u8>>,
    pub lock_bytes: Option<Vec<u8>>,
    pub previous_bytes: Option<Vec<u8>>,
    pub runtime_bytes: Option<Vec<u8>>,
}

impl FileProfileStore {
    pub fn snapshot_composed_profile(
        &self,
        id: &ProfileId,
    ) -> Result<ComposedProfileSnapshot, AppError> {
        let index = self.profile_index(id)?;
        let profile = self.manifest.profiles[index].clone();
        Ok(ComposedProfileSnapshot {
            profile,
            source_bytes: read_optional_bytes(&self.profile_path(id))?,
            lock_bytes: read_optional_bytes(&self.paths().profile_lock_file(id.as_str()))?,
            previous_bytes: read_optional_bytes(&self.snapshot_path(id))?,
            runtime_bytes: read_optional_bytes(&self.runtime_config_path())?,
        })
    }

    pub fn restore_composed_profile_snapshot(
        &mut self,
        snapshot: &ComposedProfileSnapshot,
    ) -> Result<(), AppError> {
        let id = &snapshot.profile.id;
        let index = self.profile_index(id)?;
        restore_optional_bytes(&self.profile_path(id), snapshot.source_bytes.as_deref())?;
        restore_optional_bytes(
            &self.paths().profile_lock_file(id.as_str()),
            snapshot.lock_bytes.as_deref(),
        )?;
        restore_optional_bytes(&self.snapshot_path(id), snapshot.previous_bytes.as_deref())?;
        restore_optional_bytes(
            &self.runtime_config_path(),
            snapshot.runtime_bytes.as_deref(),
        )?;
        self.manifest.profiles[index] = snapshot.profile.clone();
        self.save_manifest()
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

        let existing_index = self.profile_index(&id).ok();
        let Some(index) = existing_index else {
            let profile = Profile::new(
                id,
                name,
                ProfileSource::Composed {
                    recipe: Box::new(recipe),
                },
                UpdatePolicy::Manual,
                now,
                None,
            )?;
            self.import(profile.clone(), &output.yaml)?;
            return Ok((profile, output));
        };

        if !self.manifest.profiles[index].is_composed() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "profile already exists and is not composed",
            ));
        }
        let snapshot = self.snapshot_composed_profile(&id)?;
        let old_yaml = self.yaml(&id)?;
        let persist_result = (|| -> Result<Profile, AppError> {
            DataPaths::ensure_private_dir(&self.paths().profile_dir(id.as_str()))
                .map_err(storage_error)?;
            atomic_write_private(&self.snapshot_path(&id), old_yaml.as_bytes())
                .map_err(storage_error)?;
            atomic_write_private(&self.profile_path(&id), output.yaml.as_bytes())
                .map_err(storage_error)?;
            self.write_profile_lock(&id, &output.yaml, now)?;
            let updated = &mut self.manifest.profiles[index];
            updated.name = name;
            updated.source = ProfileSource::Composed {
                recipe: Box::new(recipe),
            };
            updated.updated_at = now;
            updated.next_update_at = None;
            updated.consecutive_failures = 0;
            updated.last_error = None;
            updated.user_agent = None;
            let persisted = updated.clone();
            self.save_manifest()?;
            Ok(persisted)
        })();
        match persist_result {
            Ok(persisted) => Ok((persisted, output)),
            Err(error) => {
                let _ = self.restore_composed_profile_snapshot(&snapshot);
                Err(error)
            }
        }
    }

    pub fn regenerate_composed_profile(
        &mut self,
        id: &ProfileId,
        now: i64,
    ) -> Result<ComposedYamlOutput, AppError> {
        let index = self.profile_index(id)?;
        let recipe = self.manifest.profiles[index]
            .composed_recipe()
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    "profile is not composed and cannot be regenerated",
                )
            })?;
        let output = compose_profile_yaml(&recipe, &self.nodes, self)?;
        self.persist_regenerated_composed_profile(id, recipe, output, now)
    }

    pub(crate) fn persist_regenerated_composed_profile(
        &mut self,
        id: &ProfileId,
        mut recipe: ComposedRecipe,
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
        recipe.fixed_nodes.retain(|node| {
            !output
                .missing_node_ids
                .iter()
                .any(|missing| missing == &node.node_id)
        });

        let snapshot = self.snapshot_composed_profile(id)?;
        let old_yaml = self.yaml(id)?;
        let persist_result = (|| -> Result<(), AppError> {
            DataPaths::ensure_private_dir(&self.paths().profile_dir(id.as_str()))
                .map_err(storage_error)?;
            atomic_write_private(&self.snapshot_path(id), old_yaml.as_bytes())
                .map_err(storage_error)?;
            atomic_write_private(&self.profile_path(id), output.yaml.as_bytes())
                .map_err(storage_error)?;
            self.write_profile_lock(id, &output.yaml, now)?;
            let updated = &mut self.manifest.profiles[index];
            updated.source = ProfileSource::Composed {
                recipe: Box::new(recipe),
            };
            updated.updated_at = now;
            updated.next_update_at = None;
            updated.consecutive_failures = 0;
            updated.last_error = None;
            self.save_manifest()
        })();
        match persist_result {
            Ok(()) => Ok(output),
            Err(error) => {
                let _ = self.restore_composed_profile_snapshot(&snapshot);
                Err(error)
            }
        }
    }
}

#[derive(Clone, Debug)]
struct NameRegex {
    expr: RegexExpr,
}

impl NameRegex {
    fn compile(pattern: &str) -> Result<Self, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut parser = RegexParser { chars, pos: 0 };
        let expr = parser.parse_expr(None)?;
        if parser.pos < parser.chars.len() {
            return Err(format!(
                "unexpected character '{}'",
                parser.chars[parser.pos]
            ));
        }
        Ok(Self { expr })
    }

    fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        for start in 0..=chars.len() {
            if !match_expr(&self.expr, &chars, start).is_empty() {
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Debug)]
struct RegexExpr {
    alternatives: Vec<Vec<RegexAtom>>,
}

#[derive(Clone, Debug)]
struct RegexAtom {
    kind: RegexAtomKind,
    min: usize,
    max: Option<usize>,
}

#[derive(Clone, Debug)]
enum RegexAtomKind {
    Start,
    End,
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    Digit {
        negated: bool,
    },
    Word {
        negated: bool,
    },
    Space {
        negated: bool,
    },
    Group(RegexExpr),
}

#[derive(Clone, Copy, Debug)]
enum ClassItem {
    Char(char),
    Range(char, char),
}

struct RegexParser {
    chars: Vec<char>,
    pos: usize,
}

impl RegexParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_expr(&mut self, stop: Option<char>) -> Result<RegexExpr, String> {
        let mut alternatives = Vec::new();
        loop {
            alternatives.push(self.parse_sequence(stop)?);
            if self.peek() == Some('|') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(RegexExpr { alternatives })
    }

    fn parse_sequence(&mut self, stop: Option<char>) -> Result<Vec<RegexAtom>, String> {
        let mut atoms = Vec::new();
        while let Some(ch) = self.peek() {
            if Some(ch) == stop || ch == '|' {
                break;
            }
            let mut atom = self.parse_atom()?;
            if let Some((min, max)) = self.parse_quantifier()? {
                atom.min = min;
                atom.max = max;
            }
            atoms.push(atom);
        }
        Ok(atoms)
    }

    fn parse_atom(&mut self) -> Result<RegexAtom, String> {
        let ch = self
            .next()
            .ok_or_else(|| "unexpected end of pattern".to_owned())?;
        let kind = match ch {
            '^' => RegexAtomKind::Start,
            '$' => RegexAtomKind::End,
            '.' => RegexAtomKind::Any,
            '(' => {
                if self.peek() == Some('?') {
                    self.pos += 1;
                    match self.next() {
                        Some(':') => {}
                        Some('i') if self.next() == Some(')') => {
                            // Matching is always case-insensitive, so `(?i)` is a no-op.
                            return Ok(RegexAtom {
                                kind: RegexAtomKind::Group(RegexExpr {
                                    alternatives: vec![Vec::new()],
                                }),
                                min: 1,
                                max: Some(1),
                            });
                        }
                        _ => return Err("unsupported group flag".to_owned()),
                    }
                }
                let group = self.parse_expr(Some(')'))?;
                if self.next() != Some(')') {
                    return Err("unclosed group".to_owned());
                }
                RegexAtomKind::Group(group)
            }
            '[' => self.parse_class()?,
            '\\' => {
                let escaped = self.next().ok_or_else(|| "trailing escape".to_owned())?;
                match escaped {
                    'd' => RegexAtomKind::Digit { negated: false },
                    'D' => RegexAtomKind::Digit { negated: true },
                    'w' => RegexAtomKind::Word { negated: false },
                    'W' => RegexAtomKind::Word { negated: true },
                    's' => RegexAtomKind::Space { negated: false },
                    'S' => RegexAtomKind::Space { negated: true },
                    'n' => RegexAtomKind::Literal('\n'),
                    't' => RegexAtomKind::Literal('\t'),
                    other => RegexAtomKind::Literal(other),
                }
            }
            '*' | '+' | '?' => {
                return Err(format!("quantifier '{ch}' has no preceding atom"));
            }
            other => RegexAtomKind::Literal(other),
        };
        Ok(RegexAtom {
            kind,
            min: 1,
            max: Some(1),
        })
    }

    fn parse_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, String> {
        let Some(ch) = self.peek() else {
            return Ok(None);
        };
        match ch {
            '*' => {
                self.pos += 1;
                Ok(Some((0, None)))
            }
            '+' => {
                self.pos += 1;
                Ok(Some((1, None)))
            }
            '?' => {
                self.pos += 1;
                Ok(Some((0, Some(1))))
            }
            '{' => {
                self.pos += 1;
                let min = self.parse_repeat_number()?;
                let max = if self.peek() == Some(',') {
                    self.pos += 1;
                    if self.peek() == Some('}') {
                        None
                    } else {
                        Some(self.parse_repeat_number()?)
                    }
                } else {
                    Some(min)
                };
                if self.next() != Some('}') {
                    return Err("unclosed repetition quantifier".to_owned());
                }
                if let Some(max) = max
                    && max < min
                {
                    return Err("repetition quantifier max is less than min".to_owned());
                }
                Ok(Some((min, max)))
            }
            _ => Ok(None),
        }
    }

    fn parse_repeat_number(&mut self) -> Result<usize, String> {
        let mut digits = String::new();
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() {
                digits.push(ch);
                self.pos += 1;
            } else {
                break;
            }
        }
        if digits.is_empty() {
            return Err("expected repetition count".to_owned());
        }
        digits
            .parse::<usize>()
            .map_err(|_| "repetition count is too large".to_owned())
    }

    fn parse_class(&mut self) -> Result<RegexAtomKind, String> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(ch) = self.next() else {
                return Err("unclosed character class".to_owned());
            };
            if ch == ']' && !first {
                break;
            }
            first = false;
            let items_for_char = self.parse_class_item(ch)?;
            if items_for_char.is_empty() {
                continue;
            }
            if items_for_char.len() == 1
                && let ClassItem::Char(start) = items_for_char[0]
                && self.peek() == Some('-')
                && self
                    .chars
                    .get(self.pos + 1)
                    .is_some_and(|next| *next != ']')
            {
                self.pos += 1;
                let end_ch = self
                    .next()
                    .ok_or_else(|| "unclosed character class range".to_owned())?;
                let end = match self.parse_class_item(end_ch)?.into_iter().next() {
                    Some(ClassItem::Char(ch)) => ch,
                    _ => return Err("invalid character class range".to_owned()),
                };
                items.push(ClassItem::Range(start, end));
            } else {
                items.extend(items_for_char);
            }
        }
        Ok(RegexAtomKind::Class { negated, items })
    }

    fn parse_class_item(&mut self, ch: char) -> Result<Vec<ClassItem>, String> {
        if ch != '\\' {
            return Ok(vec![ClassItem::Char(ch)]);
        }
        let escaped = self
            .next()
            .ok_or_else(|| "trailing escape in character class".to_owned())?;
        match escaped {
            'd' => Ok(vec![ClassItem::Range('0', '9')]),
            'w' => Ok(vec![
                ClassItem::Range('a', 'z'),
                ClassItem::Range('A', 'Z'),
                ClassItem::Range('0', '9'),
                ClassItem::Char('_'),
            ]),
            's' => Ok(vec![
                ClassItem::Char(' '),
                ClassItem::Char('\t'),
                ClassItem::Char('\n'),
                ClassItem::Char('\r'),
            ]),
            'n' => Ok(vec![ClassItem::Char('\n')]),
            't' => Ok(vec![ClassItem::Char('\t')]),
            other => Ok(vec![ClassItem::Char(other)]),
        }
    }
}

fn char_eq_ci(a: char, b: char) -> bool {
    a.eq_ignore_ascii_case(&b)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn match_class(items: &[ClassItem], negated: bool, ch: char) -> bool {
    let matched = items.iter().any(|item| match item {
        ClassItem::Char(expected) => char_eq_ci(ch, *expected),
        ClassItem::Range(start, end) => {
            let lower_ch = ch.to_ascii_lowercase();
            let lower_start = start.to_ascii_lowercase();
            let lower_end = end.to_ascii_lowercase();
            (ch >= *start && ch <= *end) || (lower_ch >= lower_start && lower_ch <= lower_end)
        }
    });
    matched != negated
}

fn match_atom_kind(kind: &RegexAtomKind, input: &[char], pos: usize) -> Vec<usize> {
    match kind {
        RegexAtomKind::Start => {
            if pos == 0 {
                vec![pos]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::End => {
            if pos == input.len() {
                vec![pos]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Group(expr) => match_expr(expr, input, pos),
        RegexAtomKind::Literal(expected) => {
            if input
                .get(pos)
                .is_some_and(|actual| char_eq_ci(*actual, *expected))
            {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Any => {
            if input.get(pos).is_some_and(|ch| *ch != '\n') {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Class { negated, items } => {
            if input
                .get(pos)
                .is_some_and(|ch| match_class(items, *negated, *ch))
            {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Digit { negated } => {
            if input
                .get(pos)
                .is_some_and(|ch| ch.is_ascii_digit() != *negated)
            {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Word { negated } => {
            if input
                .get(pos)
                .is_some_and(|ch| is_word_char(*ch) != *negated)
            {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
        RegexAtomKind::Space { negated } => {
            if input
                .get(pos)
                .is_some_and(|ch| ch.is_whitespace() != *negated)
            {
                vec![pos + 1]
            } else {
                Vec::new()
            }
        }
    }
}

fn match_atom_repeat(
    atom: &RegexAtom,
    input: &[char],
    pos: usize,
    count: usize,
    out: &mut Vec<usize>,
    depth_cap: usize,
) {
    if count >= atom.min && !out.contains(&pos) {
        out.push(pos);
    }
    if depth_cap == 0 || atom.max.is_some_and(|max| count >= max) {
        return;
    }
    for next in match_atom_kind(&atom.kind, input, pos) {
        if next == pos {
            if count < atom.min {
                match_atom_repeat(atom, input, next, count + 1, out, depth_cap - 1);
            }
            continue;
        }
        match_atom_repeat(atom, input, next, count + 1, out, depth_cap - 1);
    }
}

fn match_atoms(atoms: &[RegexAtom], input: &[char], pos: usize) -> Vec<usize> {
    let mut positions = vec![pos];
    for atom in atoms {
        let mut next_positions = Vec::new();
        for current in positions {
            match_atom_repeat(
                atom,
                input,
                current,
                0,
                &mut next_positions,
                input.len() + 1,
            );
        }
        if next_positions.is_empty() {
            return Vec::new();
        }
        positions = next_positions;
    }
    positions
}

fn match_expr(expr: &RegexExpr, input: &[char], pos: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    for alternative in &expr.alternatives {
        for end in match_atoms(alternative, input, pos) {
            if !ends.contains(&end) {
                ends.push(end);
            }
        }
    }
    ends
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

    #[test]
    fn deep_copies_fixed_and_dynamic_nodes_with_filters_and_presets() {
        let (_dir, mut store) = store("deep-copy");
        let manual = add_manual(&mut store, "HK Fixed", 1080);
        import_source(
            &mut store,
            "sub",
            r#"
proxies:
  - { name: HK-Alpha, type: socks5, server: 198.51.100.11, port: 1080 }
  - { name: US-Beta, type: ss, server: 198.51.100.12, port: 8388, cipher: aes-128-gcm, password: pass }
  - { name: SG-Gamma, type: vless, server: 198.51.100.13, port: 443, uuid: 00000000-0000-0000-0000-000000000000 }
  - { name: HK-Alpha, type: socks5, server: 198.51.100.14, port: 1081 }
rules:
  - MATCH,DIRECT
"#,
        );
        let recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: Some("HK Alias".into()),
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub".into(),
                include_regex: Some("^(HK|US)".into()),
                exclude_regex: Some("US".into()),
                protocols: vec!["SOCKS5".into(), "ss".into()],
            }],
            groups: vec![
                ComposedGroupSpec {
                    name: "Proxy".into(),
                    group_type: "select".into(),
                    include_buckets: vec!["fixed".into(), "dynamic".into()],
                    url: None,
                    interval: None,
                },
                ComposedGroupSpec {
                    name: "Auto".into(),
                    group_type: "url-test".into(),
                    include_buckets: vec!["dynamic".into()],
                    url: None,
                    interval: None,
                },
            ],
            rule_suite: ComposedRuleSuite {
                preset: "ai_dev_proxy".into(),
                custom_rules: vec![
                    "DOMAIN-SUFFIX,example.com,Proxy".into(),
                    "MATCH,DIRECT".into(),
                ],
            },
        };
        let out = compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
        assert_eq!(out.fixed_count, 1);
        assert_eq!(out.dynamic_count, 2);
        assert!(out.missing_node_ids.is_empty());
        assert!(out.warnings.iter().any(|w| w.contains("MATCH")));

        let value = parsed_composed(&out.yaml);
        let root = value.as_mapping().unwrap();
        assert!(!root.contains_key(yaml_key("dns")));
        assert!(!out.yaml.contains("\ndns:"));
        assert_eq!(
            proxy_names(&value),
            vec!["HK Alias", "HK-Alpha", "HK-Alpha (2)"]
        );
        let group = root
            .get(yaml_key("proxy-groups"))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(
            group[0]
                .get("proxies")
                .and_then(Value::as_sequence)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            group[1].get("url").and_then(Value::as_str),
            Some(DEFAULT_GROUP_URL)
        );
        assert_eq!(group[1].get("interval").and_then(Value::as_u64), Some(300));
        let rules: Vec<&str> = root
            .get(yaml_key("rules"))
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|rule| rule.as_str().unwrap())
            .collect();
        assert!(rules.contains(&"DOMAIN-SUFFIX,openai.com,Proxy"));
        assert!(rules.contains(&"DOMAIN-SUFFIX,oaistatic.com,Proxy"));
        assert!(rules.contains(&"DOMAIN-SUFFIX,oaiusercontent.com,Proxy"));
        assert!(rules.contains(&"DOMAIN-SUFFIX,anthropic.com,Proxy"));
        assert!(rules.contains(&"DOMAIN-SUFFIX,claude.ai,Proxy"));
        assert!(!rules.iter().any(|rule| rule.starts_with("GEOSITE,")));
        assert!(rules.contains(&"DOMAIN-SUFFIX,example.com,Proxy"));
        assert_eq!(
            rules
                .iter()
                .filter(|rule| rule.starts_with("MATCH,"))
                .count(),
            1
        );
        assert_eq!(rules.last().copied(), Some("MATCH,Proxy"));

        let manual_proxy = root
            .get(yaml_key("proxies"))
            .and_then(Value::as_sequence)
            .unwrap()[0]
            .as_mapping()
            .unwrap();
        assert_eq!(
            manual_proxy.get(yaml_key("name")).and_then(Value::as_str),
            Some("HK Alias")
        );
        assert_eq!(
            manual_proxy
                .get(yaml_key("password"))
                .and_then(Value::as_str),
            Some("secret")
        );
    }

    #[test]
    fn delete_manual_node_keeps_source_until_regenerate_prunes_missing_refs() {
        let (_dir, mut store) = store("regenerate");
        let manual = add_manual(&mut store, "Landing", 1080);
        let id = ProfileId::parse("composed_one").unwrap();
        let recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        let (profile, first) = store
            .compose_profile(id.clone(), "Composed One".into(), recipe, 100)
            .unwrap();
        assert!(profile.is_composed());
        assert_eq!(profile.kind_str(), "composed");
        assert_eq!(proxy_names(&parsed_composed(&first.yaml)), vec!["Landing"]);
        let original_source = store.yaml(&id).unwrap();

        store.delete_manual_node(&manual.node_id, None).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), original_source);

        let regenerated = store.regenerate_composed_profile(&id, 200).unwrap();
        assert_eq!(regenerated.missing_node_ids, vec![manual.node_id.clone()]);
        assert!(regenerated.fixed_count == 0);
        assert!(
            regenerated
                .warnings
                .iter()
                .any(|w| w.contains(&manual.node_id))
        );
        let value = parsed_composed(&regenerated.yaml);
        assert!(proxy_names(&value).is_empty());
        assert_eq!(store.yaml(&id).unwrap(), regenerated.yaml);
        let snapshot = fs::read_to_string(store.snapshot_path(&id)).unwrap();
        assert_eq!(snapshot, original_source);
        let profile = store.list().iter().find(|p| p.id == id).unwrap();
        assert!(profile.composed_recipe().unwrap().fixed_nodes.is_empty());
    }

    #[test]
    fn empty_groups_and_buckets_fall_back_to_direct_never_empty() {
        let (_dir, store) = store("empty");
        let out = compose_profile_yaml(&ComposedRecipe::default(), store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        let root = value.as_mapping().unwrap();
        assert!(
            root.get(yaml_key("proxies"))
                .unwrap()
                .as_sequence()
                .unwrap()
                .is_empty()
        );
        let groups = root
            .get(yaml_key("proxy-groups"))
            .unwrap()
            .as_sequence()
            .unwrap();
        assert_eq!(groups.len(), 2);
        for group in groups {
            let members = group.get("proxies").and_then(Value::as_sequence).unwrap();
            assert_eq!(members.len(), 1);
            assert_eq!(members[0].as_str(), Some("DIRECT"));
        }
        assert!(out.warnings.iter().filter(|w| w.contains("DIRECT")).count() >= 2);

        let custom = ComposedRecipe {
            groups: vec![ComposedGroupSpec {
                name: "OnlyFixed".into(),
                group_type: "select".into(),
                include_buckets: vec!["fixed".into()],
                url: None,
                interval: None,
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&custom, store.nodes(), &store).unwrap();
        let value = parsed_composed(&out.yaml);
        let groups = value
            .get("proxy-groups")
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(
            groups[0]
                .get("proxies")
                .and_then(Value::as_sequence)
                .unwrap()[0]
                .as_str(),
            Some("DIRECT")
        );
    }

    #[test]
    fn presets_emit_expected_offline_rules_without_dns_and_unknown_preset_errors() {
        let (_dir, store) = store("presets");
        for (preset, expected) in [
            (
                "cn_direct_global_proxy",
                vec!["DOMAIN-SUFFIX,cn,DIRECT", "MATCH,Proxy"],
            ),
            (
                "minimal_direct_proxy",
                vec!["IP-CIDR,10.0.0.0/8,DIRECT,no-resolve", "MATCH,Proxy"],
            ),
            (
                "ai_dev_proxy",
                vec![
                    "DOMAIN-SUFFIX,openai.com,Proxy",
                    "DOMAIN-SUFFIX,oaistatic.com,Proxy",
                    "DOMAIN-SUFFIX,oaiusercontent.com,Proxy",
                    "DOMAIN-SUFFIX,chatgpt.com,Proxy",
                    "DOMAIN-SUFFIX,anthropic.com,Proxy",
                    "DOMAIN-SUFFIX,claude.ai,Proxy",
                    "MATCH,Proxy",
                ],
            ),
        ] {
            let recipe = ComposedRecipe {
                rule_suite: ComposedRuleSuite {
                    preset: preset.into(),
                    custom_rules: Vec::new(),
                },
                ..Default::default()
            };
            let out = compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
            let value = parsed_composed(&out.yaml);
            assert!(value.get("dns").is_none());
            assert!(!out.yaml.contains("\ndns:"));
            let rules: Vec<&str> = value
                .get("rules")
                .and_then(Value::as_sequence)
                .unwrap()
                .iter()
                .map(|rule| rule.as_str().unwrap())
                .collect();
            for expected_rule in expected {
                assert!(
                    rules.contains(&expected_rule),
                    "{preset} missing {expected_rule}"
                );
            }
            if preset == "minimal_direct_proxy" {
                assert!(
                    !rules
                        .iter()
                        .any(|rule| rule.starts_with("DOMAIN-SUFFIX,cn,"))
                );
            }
        }

        let unknown = ComposedRecipe {
            rule_suite: ComposedRuleSuite {
                preset: "does_not_exist".into(),
                custom_rules: Vec::new(),
            },
            ..Default::default()
        };
        assert_eq!(
            compose_profile_yaml(&unknown, store.nodes(), &store)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn compose_profile_updates_existing_composed_and_rejects_non_composed_conflict() {
        let (_dir, mut store) = store("update");
        let manual = add_manual(&mut store, "Manual", 1080);
        let id = ProfileId::parse("c1").unwrap();
        let recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: Some("First".into()),
            }],
            ..Default::default()
        };
        store
            .compose_profile(id.clone(), "C1".into(), recipe, 100)
            .unwrap();
        let updated_recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: Some("Second".into()),
            }],
            ..Default::default()
        };
        let (profile, output) = store
            .compose_profile(id.clone(), "C1 Renamed".into(), updated_recipe, 200)
            .unwrap();
        assert_eq!(profile.name, "C1 Renamed");
        assert_eq!(proxy_names(&parsed_composed(&output.yaml)), vec!["Second"]);
        assert!(store.snapshot_path(&id).exists());

        import_source(
            &mut store,
            "plain",
            "proxies: []\nrules:\n  - MATCH,DIRECT\n",
        );
        let err = store
            .compose_profile(
                ProfileId::parse("plain").unwrap(),
                "Plain".into(),
                ComposedRecipe::default(),
                300,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
    }

    #[test]
    fn name_regex_supports_anchors_alternation_and_case_insensitive_matching() {
        let pattern = NameRegex::compile("^(HK|US).*[0-9]+$").unwrap();
        assert!(pattern.is_match("hk-node-12"));
        assert!(pattern.is_match("US-01"));
        assert!(!pattern.is_match("SG-01"));
        assert!(!pattern.is_match("HK-node"));
        let literal = NameRegex::compile("(?:singapore|tokyo)").unwrap();
        assert!(literal.is_match("SG Singapore 01"));
        assert!(!literal.is_match("Hong Kong"));
        assert!(NameRegex::compile("[").is_err());
    }
    #[test]
    fn disambiguates_proxy_names_colliding_with_groups_and_rejects_reserved_group_names() {
        let (_dir, mut store) = store("group-collision");
        let manual = store
            .upsert_manual_node(
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Proxy".into()),
                    hidden: None,
                    tags: None,
                    proxy: serde_yaml::from_str(
                        "type: socks5\nserver: 198.51.100.50\nport: 1080\n",
                    )
                    .unwrap(),
                },
                None,
                100,
            )
            .unwrap();
        let src = Profile::new(
            ProfileId::parse("sub-collide").unwrap(),
            "Sub",
            ProfileSource::Local,
            UpdatePolicy::Manual,
            100,
            None,
        )
        .unwrap();
        store
            .import(
                src,
                "proxies:\n  - name: Auto\n    type: ss\n    server: 198.51.100.51\n    port: 8388\n    cipher: aes-128-gcm\n    password: p\n  - name: CustomGrp\n    type: ss\n    server: 198.51.100.52\n    port: 8388\n    cipher: aes-128-gcm\n    password: p\nproxy-groups:\n  - name: G\n    type: select\n    proxies: [Auto, CustomGrp]\nrules:\n  - MATCH,G\n",
            )
            .unwrap();

        let recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-collide".into(),
                ..Default::default()
            }],
            groups: vec![
                ComposedGroupSpec {
                    name: "Proxy".into(),
                    group_type: "select".into(),
                    include_buckets: vec!["fixed".into(), "dynamic".into()],
                    url: None,
                    interval: None,
                },
                ComposedGroupSpec {
                    name: "CustomGrp".into(),
                    group_type: "select".into(),
                    include_buckets: vec!["dynamic".into()],
                    url: None,
                    interval: None,
                },
            ],
            rule_suite: ComposedRuleSuite::default(),
        };
        let out = compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
        let doc: Value = serde_yaml::from_str(&out.yaml).unwrap();
        let root = doc.as_mapping().unwrap();
        let proxy_names: Vec<&str> = root
            .get(yaml_key("proxies"))
            .unwrap()
            .as_sequence()
            .unwrap()
            .iter()
            .map(|p| {
                p.as_mapping()
                    .unwrap()
                    .get(yaml_key("name"))
                    .unwrap()
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert!(proxy_names.contains(&"Proxy (2)"), "got {proxy_names:?}");
        assert!(
            proxy_names.contains(&"CustomGrp (2)"),
            "got {proxy_names:?}"
        );
        assert!(
            !proxy_names.contains(&"Proxy"),
            "proxy must not collide with group Proxy"
        );
        assert!(
            !proxy_names.contains(&"CustomGrp"),
            "proxy must not collide with group CustomGrp"
        );

        // Reserved Mihomo built-in names must be rejected as custom group names.
        for reserved in ["DIRECT", "reject", "REJECT-DROP", "PASS", "COMPATIBLE"] {
            let bad = ComposedRecipe {
                groups: vec![ComposedGroupSpec {
                    name: reserved.into(),
                    group_type: "select".into(),
                    include_buckets: vec!["fixed".into()],
                    url: None,
                    interval: None,
                }],
                ..Default::default()
            };
            let err = compose_profile_yaml(&bad, store.nodes(), &store).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "reserved={reserved}");
        }
    }
}
