use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};

use crate::config::{
    FileProfileStore, NodeStore, Profile, ProfileSource, UpdatePolicy,
    pipeline::{compile::compile_regex, is_reserved_proxy_name},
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

fn normalize_rule_preset(raw: &str) -> Result<String, AppError> {
    let preset = raw.trim().to_ascii_lowercase();
    let preset = if preset.is_empty() {
        "cn_direct_global_proxy".to_owned()
    } else {
        preset
    };
    match preset.as_str() {
        "cn_direct_global_proxy" | "ai_dev_proxy" | "minimal_direct_proxy" => Ok(preset),
        other => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unknown composed rule_suite preset '{other}'; expected 'cn_direct_global_proxy', 'ai_dev_proxy', or 'minimal_direct_proxy'"
            ),
        )),
    }
}

fn build_rules(
    recipe: &ComposedRecipe,
    primary_group: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>, AppError> {
    let preset = normalize_rule_preset(&recipe.rule_suite.preset)?;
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
        _ => unreachable!("preset already validated"),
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

fn default_groups(include_auto: bool) -> Vec<ComposedGroupSpec> {
    let mut groups = vec![ComposedGroupSpec {
        name: DEFAULT_SELECT_GROUP.to_owned(),
        group_type: "select".to_owned(),
        include_buckets: vec!["dynamic".to_owned(), "fixed".to_owned()],
        url: None,
        interval: None,
    }];
    if include_auto {
        groups.push(ComposedGroupSpec {
            name: "Auto".to_owned(),
            group_type: "url-test".to_owned(),
            include_buckets: vec!["dynamic".to_owned()],
            url: Some(DEFAULT_GROUP_URL.to_owned()),
            interval: Some(DEFAULT_GROUP_INTERVAL),
        });
    }
    groups
}

struct ResolvedGroupSpec {
    name: String,
    group_type: String,
    include_buckets: Vec<String>,
    url: Option<String>,
    interval: Option<u64>,
}

fn resolve_group_specs(specs: Vec<ComposedGroupSpec>) -> Result<Vec<ResolvedGroupSpec>, AppError> {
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
) -> Result<(Vec<Value>, String), AppError> {
    let mut groups = Vec::with_capacity(specs.len());
    let mut first_group: Option<String> = None;
    for (index, spec) in specs.iter().enumerate() {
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
            let role = if index == 0 {
                "primary proxy group"
            } else {
                "proxy group"
            };
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "{role} '{name}' has no matching proxies; composed profile generation aborted"
                ),
            ));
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
    let primary_group = first_group.ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "composed profile requires at least one proxy group",
        )
    })?;
    Ok((groups, primary_group))
}

fn compile_dynamic_regex(
    pattern: Option<&str>,
    source_label: &str,
    field: &str,
) -> Result<Option<regex::Regex>, AppError> {
    let Some(pattern) = pattern.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    compile_regex(pattern, true).map(Some).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "dynamic source '{source_label}' has invalid {field}: {}",
                error.message
            ),
        )
    })
}

struct DynamicSourceRead {
    profile_id: String,
    matched: Vec<Mapping>,
    all_proxy_names: HashSet<String>,
}

fn read_dynamic_proxies(
    store: &FileProfileStore,
    source: &ComposedDynamicSource,
    warnings: &mut Vec<String>,
) -> Result<Option<DynamicSourceRead>, AppError> {
    let raw_profile_id = source.profile_id.trim();
    let source_label = if raw_profile_id.is_empty() {
        source.profile_id.as_str()
    } else {
        raw_profile_id
    };
    let include = compile_dynamic_regex(
        source.include_regex.as_deref(),
        source_label,
        "include_regex",
    )?;
    let exclude = compile_dynamic_regex(
        source.exclude_regex.as_deref(),
        source_label,
        "exclude_regex",
    )?;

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
            return Ok(None);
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
        return Ok(None);
    };
    if profile.is_composed() {
        push_warning(
            warnings,
            format!(
                "dynamic source profile '{}' is composed; recursive composed expansion is not supported and the source was skipped",
                profile_id.as_str()
            ),
        );
        return Ok(None);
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
            return Ok(None);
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
            return Ok(None);
        }
    };
    let Some(proxies) = root.get("proxies").and_then(Value::as_sequence) else {
        return Ok(Some(DynamicSourceRead {
            profile_id: profile_id.as_str().to_owned(),
            matched: Vec::new(),
            all_proxy_names: HashSet::new(),
        }));
    };

    let protocols: Vec<String> = source
        .protocols
        .iter()
        .map(|protocol| protocol.trim().to_ascii_lowercase())
        .filter(|protocol| !protocol.is_empty())
        .collect();

    let selected = source
        .selected_names
        .as_ref()
        .map(|names| names.iter().map(String::as_str).collect::<HashSet<_>>());
    let mut matched = Vec::new();
    let mut all_proxy_names = HashSet::new();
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
        all_proxy_names.insert(name.to_owned());
        if selected.as_ref().is_some_and(|names| !names.contains(name)) {
            continue;
        }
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
    Ok(Some(DynamicSourceRead {
        profile_id: profile_id.as_str().to_owned(),
        matched,
        all_proxy_names,
    }))
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ProxyOrigin {
    Fixed { node_id: String },
    Dynamic { profile_id: String },
}

impl ProxyOrigin {
    fn describe(&self) -> String {
        match self {
            Self::Fixed { node_id } => format!("fixed node '{node_id}'"),
            Self::Dynamic { profile_id } => format!("dynamic source '{profile_id}'"),
        }
    }
}

struct CollectedProxy {
    name: String,
    origin: ProxyOrigin,
    mapping: Mapping,
}

fn validate_dialer_proxies(
    collected: &mut [CollectedProxy],
    seen_proxies: &HashMap<String, ProxyOrigin>,
    group_names: &HashSet<String>,
    source_all_names: &HashMap<String, HashSet<String>>,
) -> Result<(), AppError> {
    let mut dialer_edges: BTreeMap<String, String> = BTreeMap::new();
    for proxy in collected.iter_mut() {
        let mut dialer_keys = proxy
            .mapping
            .keys()
            .filter_map(Value::as_str)
            .filter(|key| {
                key.eq_ignore_ascii_case("dialer-proxy") || key.eq_ignore_ascii_case("dialer_proxy")
            });
        let Some(key) = dialer_keys.next() else {
            continue;
        };
        if dialer_keys.next().is_some() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("proxy '{}' has conflicting dialer-proxy fields", proxy.name),
            ));
        }
        let key = key.to_owned();
        let raw_value = &proxy.mapping[&key];
        if raw_value.is_null() {
            continue;
        }
        let Some(raw_str) = raw_value.as_str() else {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) has a non-string dialer-proxy value",
                    proxy.name,
                    proxy.origin.describe()
                ),
            ));
        };
        let dialer = raw_str.trim().to_owned();
        if dialer.is_empty() {
            continue;
        }
        if raw_str != dialer || key != "dialer-proxy" {
            proxy.mapping.remove(yaml_key(&key));
            proxy
                .mapping
                .insert(yaml_key("dialer-proxy"), Value::String(dialer.clone()));
        }
        if is_reserved_proxy_name(&dialer) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) has invalid dialer-proxy '{dialer}': reserved built-in names cannot be used as dialer-proxy",
                    proxy.name,
                    proxy.origin.describe()
                ),
            ));
        }
        if dialer == proxy.name {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) has self-referencing dialer-proxy '{dialer}'",
                    proxy.name,
                    proxy.origin.describe()
                ),
            ));
        }
        if group_names.contains(&dialer) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) references dialer-proxy '{dialer}', which collides with composed proxy group '{dialer}' (cross-source dialer-proxy binding is not allowed)",
                    proxy.name,
                    proxy.origin.describe()
                ),
            ));
        }
        let Some(target_origin) = seen_proxies.get(&dialer) else {
            if let ProxyOrigin::Dynamic { profile_id } = &proxy.origin
                && source_all_names
                    .get(profile_id)
                    .is_some_and(|names| names.contains(&dialer))
            {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "proxy '{}' ({}) references dialer-proxy '{dialer}', which was filtered out from dynamic source '{profile_id}' and will not be auto-included",
                        proxy.name,
                        proxy.origin.describe()
                    ),
                ));
            }
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) references missing dialer-proxy '{dialer}'",
                    proxy.name,
                    proxy.origin.describe()
                ),
            ));
        };
        let same_source = match (&proxy.origin, target_origin) {
            (ProxyOrigin::Fixed { .. }, ProxyOrigin::Fixed { .. }) => true,
            (
                ProxyOrigin::Dynamic { profile_id: src },
                ProxyOrigin::Dynamic { profile_id: dst },
            ) => src == dst,
            _ => false,
        };
        if !same_source {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy '{}' ({}) references dialer-proxy '{dialer}', which resolves to {} (cross-source dialer-proxy binding is not allowed)",
                    proxy.name,
                    proxy.origin.describe(),
                    target_origin.describe()
                ),
            ));
        }
        dialer_edges.insert(proxy.name.clone(), dialer);
    }

    let mut resolved: HashSet<&str> = HashSet::new();
    for start in dialer_edges.keys() {
        if resolved.contains(start.as_str()) {
            continue;
        }
        let mut path: Vec<&str> = Vec::new();
        let mut in_path: HashSet<&str> = HashSet::new();
        let mut cur = start.as_str();
        while let Some(next) = dialer_edges.get(cur) {
            in_path.insert(cur);
            path.push(cur);
            let next_str = next.as_str();
            if in_path.contains(next_str) {
                let pos = path.iter().position(|&node| node == next_str).unwrap_or(0);
                let mut cycle: Vec<&str> = path[pos..].to_vec();
                cycle.push(next_str);
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("dialer-proxy cycle detected: {}", cycle.join(" -> ")),
                ));
            }
            if resolved.contains(next_str) {
                break;
            }
            cur = next_str;
        }
        for node in path {
            resolved.insert(node);
        }
    }

    Ok(())
}

pub fn compose_profile_yaml(
    recipe: &ComposedRecipe,
    nodes: &NodeStore,
    store: &FileProfileStore,
) -> Result<ComposedYamlOutput, AppError> {
    normalize_rule_preset(&recipe.rule_suite.preset)?;
    let explicit_groups = if recipe.groups.is_empty() {
        None
    } else {
        Some(resolve_group_specs(recipe.groups.clone())?)
    };

    let mut warnings = Vec::new();
    let mut missing_node_ids = Vec::new();
    let mut seen_proxies: HashMap<String, ProxyOrigin> = HashMap::new();
    let mut source_all_names: HashMap<String, HashSet<String>> = HashMap::new();
    let mut collected = Vec::new();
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
        let proxy_name = base_name.trim().to_owned();
        if proxy_name.is_empty() {
            push_warning(
                &mut warnings,
                format!("fixed node '{}' has no usable name; skipped", fixed.node_id),
            );
            continue;
        }
        let origin = ProxyOrigin::Fixed {
            node_id: fixed.node_id.clone(),
        };
        if is_reserved_proxy_name(&proxy_name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "proxy name '{proxy_name}' from {} conflicts with a reserved name",
                    origin.describe()
                ),
            ));
        }
        if let Some(existing_origin) = seen_proxies.get(&proxy_name) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "duplicate proxy name '{proxy_name}': already defined by {}, conflicts with {}",
                    existing_origin.describe(),
                    origin.describe()
                ),
            ));
        }
        seen_proxies.insert(proxy_name.clone(), origin.clone());
        copied.insert(yaml_key("name"), Value::String(proxy_name.clone()));
        fixed_names.push(proxy_name.clone());
        collected.push(CollectedProxy {
            name: proxy_name,
            origin,
            mapping: copied,
        });
    }

    for source in &recipe.dynamic_sources {
        let Some(read) = read_dynamic_proxies(store, source, &mut warnings)? else {
            continue;
        };
        if let Some(names) = &source.selected_names {
            for name in names {
                if !read.all_proxy_names.contains(name) {
                    push_warning(
                        &mut warnings,
                        format!("{} / {name}: selected node missing", read.profile_id),
                    );
                }
            }
        }
        source_all_names
            .entry(read.profile_id.clone())
            .or_default()
            .extend(read.all_proxy_names);
        let origin = ProxyOrigin::Dynamic {
            profile_id: read.profile_id,
        };
        for mut copied in read.matched {
            let Some(proxy_name) = map_get_str(&copied, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
            else {
                continue;
            };
            if is_reserved_proxy_name(&proxy_name) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "proxy name '{proxy_name}' from {} conflicts with a reserved name",
                        origin.describe()
                    ),
                ));
            }
            if let Some(existing_origin) = seen_proxies.get(&proxy_name) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "duplicate proxy name '{proxy_name}': already defined by {}, conflicts with {}",
                        existing_origin.describe(),
                        origin.describe()
                    ),
                ));
            }
            seen_proxies.insert(proxy_name.clone(), origin.clone());
            copied.insert(yaml_key("name"), Value::String(proxy_name.clone()));
            dynamic_names.push(proxy_name.clone());
            collected.push(CollectedProxy {
                name: proxy_name,
                origin: origin.clone(),
                mapping: copied,
            });
        }
    }

    if collected.is_empty() {
        let detail = if !missing_node_ids.is_empty() {
            format!(
                "composed profile resolved 0 proxies (missing fixed nodes: {})",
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
        None => {
            let include_auto = !dynamic_names.is_empty();
            if !include_auto && !recipe.dynamic_sources.is_empty() {
                push_warning(
                    &mut warnings,
                    "default proxy group 'Auto' was omitted because dynamic sources matched no proxies",
                );
            }
            resolve_group_specs(default_groups(include_auto))?
        }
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
                    "proxy name '{}' from {} conflicts with proxy group '{}'",
                    proxy.name,
                    proxy.origin.describe(),
                    proxy.name
                ),
            ));
        }
    }

    validate_dialer_proxies(
        &mut collected,
        &seen_proxies,
        &group_names,
        &source_all_names,
    )?;

    let (groups, primary_group) = build_proxy_groups(
        &resolved_groups,
        &fixed_names,
        &dynamic_names,
        &mut warnings,
    )?;
    let rules = build_rules(recipe, &primary_group, &mut warnings)?;
    for rule in &recipe.rule_suite.custom_rules {
        let tokens = crate::config::pipeline::compile::split_rule_tokens(rule);
        if let [kind, _, target, ..] = tokens.as_slice()
            && !kind.trim().eq_ignore_ascii_case("MATCH")
        {
            let target = target.trim();
            if !group_names.contains(target)
                && !seen_proxies.contains_key(target)
                && !is_reserved_proxy_name(target)
            {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("custom rule references missing proxy or group '{target}'"),
                ));
            }
        }
    }
    let proxies: Vec<Value> = collected
        .into_iter()
        .map(|proxy| Value::Mapping(proxy.mapping))
        .collect();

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

/// Complete pre-mutation snapshot for transactional rollback of an active
/// Composed profile overwrite or regenerate (including `runtime/runtime-config.yaml`).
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
        use super::read_optional_bytes;
        Ok(ComposedProfileSnapshot {
            profile: self.manifest.profiles[self.profile_index(id)?].clone(),
            source_bytes: read_optional_bytes(&self.profile_path(id))?,
            lock_bytes: read_optional_bytes(&self.paths().profile_lock_file(id.as_str()))?,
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
        self.manifest.profiles[index] = snapshot.profile.clone();
        // Attempt all restores, retaining the first failure.
        restore_optional_bytes(&self.profile_path(id), snapshot.source_bytes.as_deref())
            .and(restore_optional_bytes(
                &self.paths().profile_lock_file(id.as_str()),
                snapshot.lock_bytes.as_deref(),
            ))
            .and(restore_optional_bytes(
                &self.snapshot_path(id),
                snapshot.previous_bytes.as_deref(),
            ))
            .and(self.restore_runtime_snapshot(snapshot.runtime_bytes.as_deref()))
            .and(self.save_manifest())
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
        let updated_index =
            self.commit_profile_source_update(&id, &output.yaml, now, true, |updated| {
                updated.name = name;
                updated.source = ProfileSource::Composed {
                    recipe: Box::new(recipe),
                };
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

        self.commit_profile_source_update(id, &output.yaml, now, true, |updated| {
            updated.source = ProfileSource::Composed {
                recipe: Box::new(recipe),
            };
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

    #[test]
    fn exact_selection_does_not_expand_or_interpret_pattern_characters() {
        let (_dir, mut store) = store("selected-names");
        import_source(
            &mut store,
            "sub",
            "proxies:\n  - {name: 'HK.*', type: http, server: a, port: 80}\n  - {name: HK2, type: http, server: b, port: 80}\n",
        );
        let mut recipe = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub".into(),
                selected_names: Some(vec!["HK.*".into(), "Missing".into()]),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
        assert_eq!(proxy_names(&parsed_composed(&out.yaml)), ["HK.*"]);
        assert!(out.warnings.iter().any(|w| w.contains("Missing")));
        recipe.dynamic_sources[0].selected_names = Some(vec![]);
        assert!(compose_profile_yaml(&recipe, store.nodes(), &store).is_err());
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
  - { name: HK-Beta, type: socks5, server: 198.51.100.14, port: 1081 }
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
                selected_names: None,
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
        assert_eq!(proxy_names(&value), vec!["HK Alias", "HK-Alpha", "HK-Beta"]);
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
    fn delete_manual_node_keeps_source_until_regenerate_prunes_partial_and_blocks_total_missing() {
        let (_dir, mut store) = store("regenerate");
        let landing = add_manual(&mut store, "Landing", 1080);
        let backup = add_manual(&mut store, "Backup", 1081);
        let id = ProfileId::parse("composed_one").unwrap();
        let recipe = ComposedRecipe {
            fixed_nodes: vec![
                ComposedFixedNode {
                    node_id: landing.node_id.clone(),
                    alias: None,
                },
                ComposedFixedNode {
                    node_id: backup.node_id.clone(),
                    alias: None,
                },
            ],
            ..Default::default()
        };
        let (profile, first) = store
            .compose_profile(id.clone(), "Composed One".into(), recipe, 100)
            .unwrap();
        assert!(profile.is_composed());
        assert_eq!(profile.kind_str(), "composed");
        assert_eq!(
            proxy_names(&parsed_composed(&first.yaml)),
            vec!["Landing", "Backup"]
        );
        let original_source = store.yaml(&id).unwrap();

        // Deleting one of two manual nodes preserves source.yaml until regenerate.
        store.delete_manual_node(&landing.node_id, None).unwrap();
        assert_eq!(store.yaml(&id).unwrap(), original_source);

        // Partial missing: regenerate succeeds, warns, prunes deleted ref, keeps surviving node.
        let regenerated = store.regenerate_composed_profile(&id, 200).unwrap();
        assert_eq!(regenerated.missing_node_ids, vec![landing.node_id.clone()]);
        assert_eq!(regenerated.fixed_count, 1);
        assert!(
            regenerated
                .warnings
                .iter()
                .any(|w| w.contains(&landing.node_id))
        );
        let value = parsed_composed(&regenerated.yaml);
        assert_eq!(proxy_names(&value), vec!["Backup"]);
        assert_eq!(store.yaml(&id).unwrap(), regenerated.yaml);
        let snapshot = fs::read_to_string(store.snapshot_path(&id)).unwrap();
        assert_eq!(snapshot, original_source);
        let profile = store.list().iter().find(|p| p.id == id).unwrap();
        assert_eq!(profile.composed_recipe().unwrap().fixed_nodes.len(), 1);
        assert_eq!(
            profile.composed_recipe().unwrap().fixed_nodes[0].node_id,
            backup.node_id
        );

        // Deleting the last remaining node leaves 0 valid proxies -> regenerate is blocked.
        store.delete_manual_node(&backup.node_id, None).unwrap();
        let err = store.regenerate_composed_profile(&id, 300).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains(&backup.node_id));
        assert_eq!(store.yaml(&id).unwrap(), regenerated.yaml);
    }

    #[test]
    fn rejects_zero_nodes_and_empty_groups_and_omits_default_auto_for_pure_manual() {
        let (_dir, mut store) = store("empty-and-manual");

        // Zero nodes -> generation blocked (no silent DIRECT fallback).
        let err =
            compose_profile_yaml(&ComposedRecipe::default(), store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        let manual = add_manual(&mut store, "Home-Exit", 1080);

        // Pure manual with default groups omits Auto (dynamic-only) and emits only Proxy without DIRECT.
        let pure_manual = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&pure_manual, store.nodes(), &store).unwrap();
        assert_eq!(out.fixed_count, 1);
        assert_eq!(out.dynamic_count, 0);
        assert!(out.warnings.is_empty());
        let value = parsed_composed(&out.yaml);
        assert_eq!(group_names(&value), vec!["Proxy"]);
        let proxy_members: Vec<&str> = value["proxy-groups"][0]["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(proxy_members, vec!["Home-Exit"]);
        assert!(!proxy_members.contains(&"DIRECT"));

        // Explicit primary group with no matching members -> blocked.
        let empty_primary = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            groups: vec![ComposedGroupSpec {
                name: "PrimaryDynamic".into(),
                group_type: "select".into(),
                include_buckets: vec!["dynamic".into()],
                url: None,
                interval: None,
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&empty_primary, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("PrimaryDynamic"));

        // Explicit secondary group with no matching members -> blocked (never falls back to DIRECT).
        let empty_secondary = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            groups: vec![
                ComposedGroupSpec {
                    name: "Proxy".into(),
                    group_type: "select".into(),
                    include_buckets: vec!["fixed".into()],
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
            ..Default::default()
        };
        let err = compose_profile_yaml(&empty_secondary, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Auto"));

        // Unknown bucket combined with a valid bucket still warns and succeeds.
        let unknown_bucket_with_valid = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            groups: vec![ComposedGroupSpec {
                name: "Proxy".into(),
                group_type: "select".into(),
                include_buckets: vec!["bogus".into(), "fixed".into()],
                url: None,
                interval: None,
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&unknown_bucket_with_valid, store.nodes(), &store).unwrap();
        assert!(out.warnings.iter().any(|w| w.contains("bogus")));
    }

    #[test]
    fn presets_emit_expected_offline_rules_without_dns_and_unknown_preset_errors() {
        let (_dir, mut store) = store("presets");
        let manual = add_manual(&mut store, "Preset-Node", 1080);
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
                fixed_nodes: vec![ComposedFixedNode {
                    node_id: manual.node_id.clone(),
                    alias: None,
                }],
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
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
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
        let valid_recipe = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: Some("Third".into()),
            }],
            ..Default::default()
        };
        let err = store
            .compose_profile(
                ProfileId::parse("plain").unwrap(),
                "Plain".into(),
                valid_recipe,
                300,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
    }

    #[test]
    fn unified_regex_preserves_case_insensitive_matching_and_errors_on_invalid_patterns() {
        let pattern = compile_dynamic_regex(Some("^(HK|US).*[0-9]+$"), "sub", "include_regex")
            .unwrap()
            .unwrap();
        assert!(pattern.is_match("hk-node-12"));
        assert!(pattern.is_match("US-01"));
        assert!(!pattern.is_match("SG-01"));
        assert!(!pattern.is_match("HK-node"));

        let literal = compile_dynamic_regex(Some("(?:singapore|tokyo)"), "sub", "include_regex")
            .unwrap()
            .unwrap();
        assert!(literal.is_match("SG Singapore 01"));
        assert!(!literal.is_match("Hong Kong"));

        let cs_override = compile_dynamic_regex(Some("(?-i)^HK-\\d+$"), "sub", "include_regex")
            .unwrap()
            .unwrap();
        assert!(cs_override.is_match("HK-01"));
        assert!(!cs_override.is_match("hk-01"));

        // Invalid syntax, oversized pattern, and pathological size blowup must error directly.
        assert_eq!(
            compile_dynamic_regex(Some("["), "sub", "include_regex")
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            compile_dynamic_regex(Some(&"a".repeat(513)), "sub", "include_regex")
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        assert_eq!(
            compile_dynamic_regex(Some("(a{100}){100}"), "sub", "exclude_regex")
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        // compose_profile_yaml rejects invalid include_regex / exclude_regex instead of warning & ignoring.
        let (_dir, mut store) = store("bad-regex");
        let manual = add_manual(&mut store, "Fallback-Manual", 1080);
        import_source(
            &mut store,
            "sub",
            "proxies:\n  - { name: HK-01, type: socks5, server: 198.51.100.11, port: 1080 }\nrules:\n  - MATCH,DIRECT\n",
        );

        let bad_include = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub".into(),
                include_regex: Some("[unclosed".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&bad_include, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("sub"));
        assert!(err.message.contains("include_regex"));

        let bad_exclude = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: manual.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub".into(),
                exclude_regex: Some("(unclosed".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&bad_exclude, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("sub"));
        assert!(err.message.contains("exclude_regex"));
    }

    #[test]
    fn rejects_duplicate_reserved_and_group_name_conflicts_with_sources_without_renaming() {
        let (_dir, mut store) = store("name-conflicts");
        let fixed_a = add_manual(&mut store, "Shared-Node", 1080);
        let fixed_b = add_manual(&mut store, "Other-Fixed", 1081);
        let fixed_auto = add_manual(&mut store, "Auto", 1082);
        let fixed_proxy = add_manual(&mut store, "Proxy", 1083);

        import_source(
            &mut store,
            "sub-dup",
            r#"
proxies:
  - { name: HK-Dup, type: socks5, server: 198.51.100.11, port: 1080 }
  - { name: HK-Dup, type: socks5, server: 198.51.100.12, port: 1080 }
rules:
  - MATCH,DIRECT
"#,
        );
        import_source(
            &mut store,
            "sub-a",
            r#"
proxies:
  - { name: Shared-Node, type: socks5, server: 198.51.100.21, port: 1080 }
  - { name: CustomGrp, type: socks5, server: 198.51.100.22, port: 1080 }
rules:
  - MATCH,DIRECT
"#,
        );
        import_source(
            &mut store,
            "sub-b",
            r#"
proxies:
  - { name: Shared-Node, type: socks5, server: 198.51.100.31, port: 1080 }
rules:
  - MATCH,DIRECT
"#,
        );
        import_source(
            &mut store,
            "sub-reserved",
            r#"
proxies:
  - { name: REJECT, type: socks5, server: 198.51.100.41, port: 1080 }
rules:
  - MATCH,DIRECT
"#,
        );

        // 1) Duplicate within the same dynamic source.
        let dup_same_dynamic = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-dup".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&dup_same_dynamic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("HK-Dup"));
        assert!(err.message.contains("sub-dup"));

        // 2) Duplicate across two dynamic sources.
        let dup_two_dynamic = ComposedRecipe {
            dynamic_sources: vec![
                ComposedDynamicSource {
                    profile_id: "sub-a".into(),
                    include_regex: Some("^Shared-Node$".into()),
                    ..Default::default()
                },
                ComposedDynamicSource {
                    profile_id: "sub-b".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let err = compose_profile_yaml(&dup_two_dynamic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Shared-Node"));
        assert!(err.message.contains("sub-a"));
        assert!(err.message.contains("sub-b"));

        // 3) Duplicate across fixed node and dynamic source.
        let dup_fixed_dynamic = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_a.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^Shared-Node$".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&dup_fixed_dynamic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Shared-Node"));
        assert!(err.message.contains(&fixed_a.node_id));
        assert!(err.message.contains("sub-a"));

        // 4) Duplicate across two fixed nodes via alias.
        let dup_fixed_fixed = ComposedRecipe {
            fixed_nodes: vec![
                ComposedFixedNode {
                    node_id: fixed_a.node_id.clone(),
                    alias: None,
                },
                ComposedFixedNode {
                    node_id: fixed_b.node_id.clone(),
                    alias: Some("Shared-Node".into()),
                },
            ],
            ..Default::default()
        };
        let err = compose_profile_yaml(&dup_fixed_fixed, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Shared-Node"));
        assert!(err.message.contains(&fixed_a.node_id));
        assert!(err.message.contains(&fixed_b.node_id));

        // 5) Reserved proxy name from fixed alias and dynamic source.
        for reserved in ["DIRECT", "global", "Verge-Tailscale", "Verge-Tap"] {
            let bad_fixed = ComposedRecipe {
                fixed_nodes: vec![ComposedFixedNode {
                    node_id: fixed_b.node_id.clone(),
                    alias: Some(reserved.into()),
                }],
                ..Default::default()
            };
            let err = compose_profile_yaml(&bad_fixed, store.nodes(), &store).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "reserved={reserved}");
            assert!(err.message.contains(&fixed_b.node_id));
        }
        let bad_dyn_reserved = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-reserved".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&bad_dyn_reserved, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("REJECT"));
        assert!(err.message.contains("sub-reserved"));

        // 6) Proxy name colliding with default or custom group name errors (no auto-renaming).
        let collide_default_proxy = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_proxy.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&collide_default_proxy, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Proxy"));
        assert!(err.message.contains(&fixed_proxy.node_id));

        let collide_custom_group = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^CustomGrp$".into()),
                ..Default::default()
            }],
            groups: vec![ComposedGroupSpec {
                name: "CustomGrp".into(),
                group_type: "select".into(),
                include_buckets: vec!["dynamic".into()],
                url: None,
                interval: None,
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&collide_custom_group, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("CustomGrp"));
        assert!(err.message.contains("sub-a"));

        // Pure manual node named "Auto" does NOT collide when default Auto is omitted.
        let manual_named_auto = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_auto.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&manual_named_auto, store.nodes(), &store).unwrap();
        assert_eq!(proxy_names(&parsed_composed(&out.yaml)), vec!["Auto"]);
        assert_eq!(group_names(&parsed_composed(&out.yaml)), vec!["Proxy"]);

        // Reserved Mihomo/Verge names must be rejected as custom group names.
        for reserved in [
            "DIRECT",
            "reject",
            "REJECT-DROP",
            "PASS",
            "COMPATIBLE",
            "GLOBAL",
            "Verge-Tailscale",
            "Verge-Tap",
        ] {
            let bad = ComposedRecipe {
                fixed_nodes: vec![ComposedFixedNode {
                    node_id: fixed_b.node_id.clone(),
                    alias: None,
                }],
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

    #[test]
    fn dialer_proxy_allows_same_source_and_rejects_filtered_missing_cross_source_and_cycles() {
        let (_dir, mut store) = store("dialer-proxy");

        import_source(
            &mut store,
            "sub-a",
            r#"
proxies:
  - { name: Relay-A, type: ss, server: 198.51.100.1, port: 8388, cipher: aes-128-gcm, password: p }
  - { name: Exit-A, type: socks5, server: 198.51.100.2, port: 1080, dialer-proxy: Relay-A }
  - { name: Group-Dialer-A, type: socks5, server: 198.51.100.3, port: 1080, dialer-proxy: Proxy }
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
        import_source(
            &mut store,
            "sub-cycle",
            r#"
proxies:
  - { name: Loop-1, type: socks5, server: 198.51.100.51, port: 1080, dialer-proxy: Loop-2 }
  - { name: Loop-2, type: socks5, server: 198.51.100.52, port: 1080, dialer-proxy: Loop-1 }
rules:
  - MATCH,DIRECT
"#,
        );

        let fixed_relay = add_manual(&mut store, "Fixed-Relay", 1080);
        let fixed_exit = add_manual_with_yaml(
            &mut store,
            "Fixed-Exit",
            "type: socks5\nserver: 198.51.100.60\nport: 1080\ndialer-proxy: Fixed-Relay\n",
        );
        let fixed_cross_sub = add_manual_with_yaml(
            &mut store,
            "Fixed-Cross",
            "type: socks5\nserver: 198.51.100.61\nport: 1080\ndialer-proxy: Relay-A\n",
        );
        let fixed_named_relay_a = add_manual(&mut store, "Relay-A", 1089);

        // 1) Same dynamic source: Relay-A + Exit-A both selected -> succeeds.
        let valid_dynamic_chain = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^(Relay-A|Exit-A)$".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let out = compose_profile_yaml(&valid_dynamic_chain, store.nodes(), &store).unwrap();
        assert_eq!(
            proxy_names(&parsed_composed(&out.yaml)),
            vec!["Relay-A", "Exit-A"]
        );

        // 2) Same fixed node pool: Fixed-Relay + Fixed-Exit both selected -> succeeds.
        let valid_fixed_chain = ComposedRecipe {
            fixed_nodes: vec![
                ComposedFixedNode {
                    node_id: fixed_relay.node_id.clone(),
                    alias: None,
                },
                ComposedFixedNode {
                    node_id: fixed_exit.node_id.clone(),
                    alias: None,
                },
            ],
            ..Default::default()
        };
        let out = compose_profile_yaml(&valid_fixed_chain, store.nodes(), &store).unwrap();
        assert_eq!(
            proxy_names(&parsed_composed(&out.yaml)),
            vec!["Fixed-Relay", "Fixed-Exit"]
        );

        // 3) Filtered-out dialer-proxy in dynamic source is NOT auto-included and errors clearly.
        let filtered_dialer = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^Exit-A$".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&filtered_dialer, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Relay-A"));
        assert!(err.message.contains("filtered out"));
        assert!(err.message.contains("sub-a"));

        // 4) Missing dialer-proxy on fixed node errors.
        let missing_fixed_dialer = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_exit.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&missing_fixed_dialer, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Fixed-Relay"));
        assert!(err.message.contains(&fixed_exit.node_id));

        // 5) Cross-source misbinding: sub-a Exit-A (dialer-proxy: Relay-A filtered out) must NOT bind to sub-b's Relay-A.
        let cross_dynamic = ComposedRecipe {
            dynamic_sources: vec![
                ComposedDynamicSource {
                    profile_id: "sub-a".into(),
                    include_regex: Some("^Exit-A$".into()),
                    ..Default::default()
                },
                ComposedDynamicSource {
                    profile_id: "sub-b".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let err = compose_profile_yaml(&cross_dynamic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("sub-a"));
        assert!(err.message.contains("sub-b"));
        assert!(err.message.contains("cross-source"));

        // 6) Cross-source misbinding: sub-a Exit-A must NOT bind to a fixed node named Relay-A.
        let cross_dynamic_to_fixed = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_named_relay_a.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^Exit-A$".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&cross_dynamic_to_fixed, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("sub-a"));
        assert!(err.message.contains(&fixed_named_relay_a.node_id));

        // 7) Cross-source misbinding: fixed node must NOT bind dialer-proxy to a dynamic source proxy.
        let cross_fixed_to_dynamic = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: fixed_cross_sub.node_id.clone(),
                alias: None,
            }],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-b".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&cross_fixed_to_dynamic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains(&fixed_cross_sub.node_id));
        assert!(err.message.contains("sub-b"));

        // 8) Cross-source misbinding: dynamic proxy dialer-proxy colliding with composed group Proxy errors.
        let cross_to_group = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-a".into(),
                include_regex: Some("^Group-Dialer-A$".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&cross_to_group, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("Proxy"));
        assert!(err.message.contains("sub-a"));

        // 9) Dialer-proxy cycle within the same source is rejected.
        let cyclic = ComposedRecipe {
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "sub-cycle".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let err = compose_profile_yaml(&cyclic, store.nodes(), &store).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(err.message.contains("cycle"));
    }

    #[test]
    fn preserves_partial_missing_warnings_when_surviving_nodes_exist() {
        let (_dir, mut store) = store("partial-missing");
        let surviving = add_manual(&mut store, "Surviving-Node", 1080);

        let recipe = ComposedRecipe {
            fixed_nodes: vec![
                ComposedFixedNode {
                    node_id: surviving.node_id.clone(),
                    alias: None,
                },
                ComposedFixedNode {
                    node_id: "nd_missing_01".into(),
                    alias: None,
                },
            ],
            dynamic_sources: vec![ComposedDynamicSource {
                profile_id: "missing-sub".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let out = compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
        assert_eq!(out.fixed_count, 1);
        assert_eq!(out.dynamic_count, 0);
        assert_eq!(out.missing_node_ids, vec!["nd_missing_01".to_owned()]);
        assert!(out.warnings.iter().any(|w| w.contains("nd_missing_01")));
        assert!(out.warnings.iter().any(|w| w.contains("missing-sub")));
        assert!(out.warnings.iter().any(|w| w.contains("Auto")));

        let value = parsed_composed(&out.yaml);
        assert_eq!(proxy_names(&value), vec!["Surviving-Node"]);
        assert_eq!(group_names(&value), vec!["Proxy"]);
    }

    #[test]
    fn composed_persist_and_regenerate_skip_runtime_read_and_roll_back_on_manifest_failure() {
        let (dir, mut store) = store("composed-tx-rollback");
        let paths = crate::config::DataPaths::new(&dir.0);
        let node_a = add_manual(&mut store, "Node-A", 1080);
        let node_b = add_manual(&mut store, "Node-B", 1081);
        let id = ProfileId::parse("comp-tx").unwrap();

        let recipe_v1 = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: node_a.node_id.clone(),
                alias: None,
            }],
            ..Default::default()
        };
        store
            .compose_profile(id.clone(), "Comp V1".into(), recipe_v1, 100)
            .unwrap();

        // Placing a directory at runtime-config.yaml ensures compose_profile / regenerate_composed_profile
        // never read unrelated runtime artifacts during normal persistence.
        let runtime_path = paths.runtime_config_yaml();
        fs::create_dir_all(&runtime_path).unwrap();

        let recipe_v2 = ComposedRecipe {
            fixed_nodes: vec![
                ComposedFixedNode {
                    node_id: node_a.node_id.clone(),
                    alias: None,
                },
                ComposedFixedNode {
                    node_id: node_b.node_id.clone(),
                    alias: None,
                },
            ],
            ..Default::default()
        };
        store
            .compose_profile(id.clone(), "Comp V2".into(), recipe_v2.clone(), 200)
            .unwrap();
        assert!(runtime_path.is_dir());

        let source_path = paths.profile_source_file(id.as_str());
        let previous_path = paths.profile_previous_file(id.as_str());
        let lock_path = paths.profile_lock_file(id.as_str());
        let manifest_path = paths.profiles_manifest_file();

        let v2_source = fs::read(&source_path).unwrap();
        let v2_previous = fs::read(&previous_path).unwrap();
        let v2_lock = fs::read(&lock_path).unwrap();
        let v2_manifest = fs::read(&manifest_path).unwrap();
        let v2_profile = store.list().iter().find(|p| p.id == id).unwrap().clone();

        // 1) Manifest failure during compose_profile overwrite restores previous, source, lock, and manifest.
        fs::remove_file(&manifest_path).unwrap();
        fs::create_dir(&manifest_path).unwrap();
        let recipe_v3 = ComposedRecipe {
            fixed_nodes: vec![ComposedFixedNode {
                node_id: node_a.node_id.clone(),
                alias: Some("Node-A-V3".into()),
            }],
            ..Default::default()
        };
        let err = store
            .compose_profile(id.clone(), "Comp V3".into(), recipe_v3, 300)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );

        // 2) Manifest failure during regenerate_composed_profile restores previous, source, lock, and recipe.
        store.delete_manual_node(&node_b.node_id, None).unwrap();
        let err = store.regenerate_composed_profile(&id, 400).unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );

        // 3) Restoring manifest & runtime allows explicit active snapshot/restore to round-trip all 4 files.
        fs::remove_dir(&manifest_path).unwrap();
        fs::write(&manifest_path, &v2_manifest).unwrap();
        fs::remove_dir(&runtime_path).unwrap();
        fs::write(&runtime_path, b"runtime-v2\n").unwrap();
        let active_snapshot = store.snapshot_composed_profile(&id).unwrap();
        assert_eq!(
            active_snapshot.runtime_bytes.as_deref(),
            Some(&b"runtime-v2\n"[..])
        );

        store.regenerate_composed_profile(&id, 500).unwrap();
        fs::write(&runtime_path, b"runtime-v3\n").unwrap();
        store
            .restore_composed_profile_snapshot(&active_snapshot)
            .unwrap();
        assert_eq!(fs::read(&source_path).unwrap(), v2_source);
        assert_eq!(fs::read(&previous_path).unwrap(), v2_previous);
        assert_eq!(fs::read(&lock_path).unwrap(), v2_lock);
        assert_eq!(fs::read(&runtime_path).unwrap(), b"runtime-v2\n");
        assert_eq!(
            store.list().iter().find(|p| p.id == id).unwrap(),
            &v2_profile
        );
    }
}
