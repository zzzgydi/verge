//! Isolated Mihomo-native HTTP `rule-provider` first-run readiness checker.
//!
//! Ensures every HTTP `rule-provider` actually referenced by a candidate
//! runtime YAML has a valid local cache file under the production Mihomo
//! working directory (`runtime/mihomo`) before activating the profile.
//!
//! Key invariants:
//! - Only `type: http` providers actually referenced by `rules` (including
//!   logical rules and reachable `sub-rules`) are checked.
//! - Valid existing local cache files are reused directly without spawning a
//!   core process.
//! - Missing or invalid cache files are downloaded natively by an isolated
//!   temporary `verge-mihomo` process (never a custom HTTP downloader) using a
//!   private `0700` temporary working directory, `0600` config, scrubbed
//!   environment, random loopback `external-controller`, and random `secret`.
//! - Never enables system proxy, TUN, DNS listener, production proxy ports, or
//!   reads/writes production `cache.db`.
//! - Verifies every missing provider via `GET /providers/rules` (`ruleCount > 0`)
//!   and validates the written cache file before atomically promoting all
//!   missing cache files into production `working_dir`.
//! - RAII guards guarantee process-group/job termination, pipe draining, and
//!   temporary directory cleanup on success, error, timeout, or panic.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_yaml::{Mapping, Value};

use super::{ControllerRequest, ControllerTransport, TcpControllerTransport};
use crate::domain::{AppError, ErrorCode};

const DEFAULT_READINESS_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const CONTROLLER_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const MAX_ERROR_DETAIL_CHARS: usize = 1024;
const MAX_TEXT_CACHE_INSPECT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RULE_EXPR_DEPTH: usize = 32;
const MIN_MRS_CACHE_BYTES: u64 = 8;
const ZSTD_FRAME_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
const TEMP_DIR_PREFIX: &str = "verge-rule-ready-";

const RESERVED_BUILTIN_NAMES: [&str; 6] = [
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "PASS",
    "COMPATIBLE",
    "GLOBAL",
];

/// Ensures all HTTP `rule-providers` actually referenced by `yaml` have valid
/// local cache files under production `working_dir` (`runtime/mihomo`).
///
/// Providers that already hit a valid local cache are left untouched. Missing
/// or invalid caches are fetched by an isolated temporary Mihomo process using
/// `binary`, verified via `GET /providers/rules` (`ruleCount > 0`), and
/// atomically promoted into `working_dir`.
pub(crate) fn ensure_ready(binary: &Path, working_dir: &Path, yaml: &str) -> Result<(), AppError> {
    ensure_ready_with_timeout(binary, working_dir, yaml, DEFAULT_READINESS_TIMEOUT)
}

fn ensure_ready_with_timeout(
    binary: &Path,
    working_dir: &Path,
    yaml: &str,
    timeout: Duration,
) -> Result<(), AppError> {
    if timeout.is_zero() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "rule-provider readiness timeout must be greater than zero",
        ));
    }

    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    let root: Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("candidate runtime YAML is invalid: {error}"),
        )
    })?;
    let root_map = root.as_mapping().ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "candidate runtime YAML must be a mapping",
        )
    })?;

    let referenced = extract_referenced_http_providers(root_map, working_dir)?;
    if referenced.is_empty() {
        return Ok(());
    }

    let mut missing = Vec::new();
    for spec in referenced {
        if !is_valid_production_cache(working_dir, &spec.rel_path, spec.format)? {
            missing.push(spec);
        }
    }
    if missing.is_empty() {
        return Ok(());
    }

    if !binary.is_file() {
        return Err(super::core_error(format!(
            "Mihomo binary does not exist: {}",
            binary.display()
        )));
    }

    let (reserved_listener, controller_addr) = reserve_loopback_controller_addr()?;
    let secret = generate_controller_secret()?;
    let isolated = build_isolated_readiness_config(root_map, &missing, controller_addr, &secret)?;

    let temp_dir = PrivateTempDir::create()?;
    for spec in &missing {
        prepare_temp_provider_parent(temp_dir.path(), &spec.rel_path)?;
    }

    let config_path = temp_dir.path().join("config.yaml");
    atomic_write_private(&config_path, isolated.yaml.as_bytes()).map_err(storage_io_error)?;

    let mut process =
        IsolatedCoreProcess::spawn(binary, temp_dir.path(), &config_path, reserved_listener)?;

    let ready_result = poll_providers_until_ready(
        &mut process,
        controller_addr,
        &secret,
        &missing,
        temp_dir.path(),
        timeout,
        &isolated.sensitive_values,
    );

    // Stop and reap the isolated core before reading or promoting temp cache
    // files so every file handle is flushed and closed on all platforms.
    process.shutdown();
    ready_result?;

    promote_cache_files(temp_dir.path(), working_dir, &missing)?;
    Ok(())
}

// -----------------------------------------------------------------------------
// Rule & provider parsing
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RuleProviderFormat {
    Yaml,
    Text,
    Mrs,
}

impl RuleProviderFormat {
    fn parse(value: Option<&Value>, provider_name: &str) -> Result<Self, AppError> {
        match value {
            None | Some(Value::Null) => Ok(Self::Yaml),
            Some(Value::String(raw)) => match raw.trim().to_ascii_lowercase().as_str() {
                "" | "yaml" => Ok(Self::Yaml),
                "text" => Ok(Self::Text),
                "mrs" => Ok(Self::Mrs),
                other => Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "HTTP rule-provider '{provider_name}' has unsupported format '{other}'"
                    ),
                )),
            },
            Some(_) => Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("HTTP rule-provider '{provider_name}' has non-string 'format'"),
            )),
        }
    }
}

#[derive(Clone, Debug)]
struct HttpRuleProviderSpec {
    name: String,
    rel_path: PathBuf,
    format: RuleProviderFormat,
    proxy: Option<String>,
    isolated_mapping: Mapping,
}

fn extract_referenced_http_providers(
    root: &Mapping,
    working_dir: &Path,
) -> Result<Vec<HttpRuleProviderSpec>, AppError> {
    let referenced_names = collect_referenced_rule_provider_names(root);
    if referenced_names.is_empty() {
        return Ok(Vec::new());
    }

    let providers_map = root.get("rule-providers").and_then(Value::as_mapping);
    let mut seen_paths: HashMap<PathBuf, String> = HashMap::new();
    let mut specs = Vec::new();

    for name in referenced_names {
        let Some(provider_map) = providers_map
            .and_then(|map| map.get(name.as_str()))
            .and_then(Value::as_mapping)
        else {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("rule references undefined rule-provider '{name}'"),
            ));
        };

        let provider_type = provider_map
            .get("type")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("rule-provider '{name}' is missing string 'type'"),
                )
            })?;

        if !provider_type.eq_ignore_ascii_case("http") {
            continue;
        }

        let url = provider_map
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("HTTP rule-provider '{name}' is missing string 'url'"),
                )
            })?;
        if !(url.starts_with("http://") || url.starts_with("https://"))
            || url.chars().any(char::is_control)
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("HTTP rule-provider '{name}' must use a valid HTTP or HTTPS URL"),
            ));
        }

        let format = RuleProviderFormat::parse(provider_map.get("format"), &name)?;

        let raw_path = provider_map
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "HTTP rule-provider '{name}' must specify a cache 'path' under the Mihomo working directory"
                    ),
                )
            })?;
        let rel_path = normalize_provider_rel_path(working_dir, raw_path, &name)?;
        if let Some(existing_owner) = seen_paths.insert(rel_path.clone(), name.clone()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "HTTP rule-providers '{existing_owner}' and '{name}' target the same cache path '{}'",
                    slash_path(&rel_path)
                ),
            ));
        }

        let proxy = match provider_map.get("proxy") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if trimmed.chars().any(char::is_control) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("HTTP rule-provider '{name}' has control characters in 'proxy'"),
                    ));
                } else {
                    Some(trimmed.to_owned())
                }
            }
            Some(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("HTTP rule-provider '{name}' has non-string 'proxy'"),
                ));
            }
        };

        let mut isolated_mapping = provider_map.clone();
        isolated_mapping.insert(
            yaml_key("path"),
            Value::String(format!("./{}", slash_path(&rel_path))),
        );
        if let Some(proxy_name) = &proxy {
            isolated_mapping.insert(yaml_key("proxy"), Value::String(proxy_name.clone()));
        } else {
            isolated_mapping.remove("proxy");
        }

        specs.push(HttpRuleProviderSpec {
            name,
            rel_path,
            format,
            proxy,
            isolated_mapping,
        });
    }

    Ok(specs)
}

fn collect_referenced_rule_provider_names(root: &Mapping) -> BTreeSet<String> {
    let mut providers = BTreeSet::new();
    let mut pending_sub_rules = VecDeque::new();
    let mut visited_sub_rules = HashSet::new();

    if let Some(rules) = root.get("rules").and_then(Value::as_sequence) {
        for rule in rules {
            if let Some(line) = rule.as_str() {
                collect_from_rule_line(line, &mut providers, &mut pending_sub_rules);
            }
        }
    }

    let sub_rules_map = root.get("sub-rules").and_then(Value::as_mapping);
    while let Some(sub_name) = pending_sub_rules.pop_front() {
        if !visited_sub_rules.insert(sub_name.clone()) {
            continue;
        }
        let Some(sub_list) = sub_rules_map
            .and_then(|map| map.get(sub_name.as_str()))
            .and_then(Value::as_sequence)
        else {
            continue;
        };
        for rule in sub_list {
            if let Some(line) = rule.as_str() {
                collect_from_rule_line(line, &mut providers, &mut pending_sub_rules);
            }
        }
    }

    providers
}

fn collect_from_rule_line(
    raw: &str,
    providers: &mut BTreeSet<String>,
    sub_rules: &mut VecDeque<String>,
) {
    let trimmed = raw.trim();
    let Some((kind_raw, rest)) = trimmed.split_once(',') else {
        return;
    };
    let kind = kind_raw.trim();
    if kind.eq_ignore_ascii_case("RULE-SET") {
        let name = rest.split(',').next().unwrap_or("").trim();
        if !name.is_empty() {
            providers.insert(name.to_owned());
        }
        return;
    }
    if kind.eq_ignore_ascii_case("AND")
        || kind.eq_ignore_ascii_case("OR")
        || kind.eq_ignore_ascii_case("NOT")
    {
        let expr = match split_last_depth0_comma(rest) {
            Some((condition, _target)) => condition,
            None => rest,
        };
        collect_from_logical_expr(expr, providers, 0);
        return;
    }
    if kind.eq_ignore_ascii_case("SUB-RULE")
        && let Some((condition, target)) = split_last_depth0_comma(rest)
    {
        let sub_name = target.trim();
        if !sub_name.is_empty() {
            sub_rules.push_back(sub_name.to_owned());
        }
        collect_from_logical_expr(condition, providers, 0);
    }
}

fn collect_from_logical_expr(raw: &str, providers: &mut BTreeSet<String>, depth: usize) {
    if depth >= MAX_RULE_EXPR_DEPTH {
        return;
    }
    let mut expr = raw.trim();
    while let Some(inner) = strip_enclosing_parens(expr) {
        expr = inner.trim();
    }
    if expr.is_empty() {
        return;
    }

    let parts = split_depth0_commas(expr);
    if parts.len() > 1 && parts.iter().all(|part| part.trim().starts_with('(')) {
        for part in parts {
            collect_from_logical_expr(part, providers, depth + 1);
        }
        return;
    }

    let Some((kind_raw, rest)) = expr.split_once(',') else {
        return;
    };
    let kind = kind_raw.trim();
    if kind.eq_ignore_ascii_case("RULE-SET") {
        let name = rest.split(',').next().unwrap_or("").trim();
        if !name.is_empty() {
            providers.insert(name.to_owned());
        }
    } else if kind.eq_ignore_ascii_case("AND")
        || kind.eq_ignore_ascii_case("OR")
        || kind.eq_ignore_ascii_case("NOT")
    {
        collect_from_logical_expr(rest, providers, depth + 1);
    }
}

fn strip_enclosing_parens(s: &str) -> Option<&str> {
    if !s.starts_with('(') || !s.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    let last_idx = s.len() - 1;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && idx < last_idx {
                    return None;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then(|| &s[1..last_idx])
}

fn split_depth0_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn split_last_depth0_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut last_comma = None;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => last_comma = Some(idx),
            _ => {}
        }
    }
    last_comma.map(|idx| (&s[..idx], &s[idx + 1..]))
}

// -----------------------------------------------------------------------------
// Cache path normalization & local cache validation
// -----------------------------------------------------------------------------

fn normalize_provider_rel_path(
    working_dir: &Path,
    raw_path: &str,
    provider_name: &str,
) -> Result<PathBuf, AppError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("HTTP rule-provider '{provider_name}' has an empty or invalid 'path'"),
        ));
    }

    let raw_candidate = Path::new(trimmed);
    let relative_source: PathBuf = if raw_candidate.is_absolute() {
        let stripped = raw_candidate
            .strip_prefix(working_dir)
            .or_else(|_| {
                dunce::simplified(raw_candidate).strip_prefix(dunce::simplified(working_dir))
            })
            .map_err(|_| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "HTTP rule-provider '{provider_name}' cache path must stay inside the Mihomo working directory"
                    ),
                )
            })?;
        stripped.to_path_buf()
    } else {
        // Normalize Windows-style separators so `..\` cannot slip through on Unix.
        PathBuf::from(trimmed.replace('\\', "/"))
    };

    let mut normalized = PathBuf::new();
    for component in relative_source.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(segment) => {
                let seg_str = segment.to_string_lossy();
                if seg_str.is_empty() || seg_str.contains('\\') || seg_str.contains('/') {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("HTTP rule-provider '{provider_name}' has an invalid path segment"),
                    ));
                }
                normalized.push(segment);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "HTTP rule-provider '{provider_name}' cache path must not escape the Mihomo working directory"
                    ),
                ));
            }
        }
    }

    if normalized.as_os_str().is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "HTTP rule-provider '{provider_name}' cache path cannot point to the working directory root"
            ),
        ));
    }

    let is_protected_root_file = normalized.parent().is_none_or(|p| p.as_os_str().is_empty())
        && normalized
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("cache.db") || name.eq_ignore_ascii_case("config.yaml")
            });
    if is_protected_root_file {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "HTTP rule-provider '{provider_name}' cache path cannot target protected Mihomo runtime files"
            ),
        ));
    }

    Ok(normalized)
}

fn slash_path(rel_path: &Path) -> String {
    rel_path
        .components()
        .filter_map(|component| match component {
            Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn is_valid_production_cache(
    working_dir: &Path,
    rel_path: &Path,
    format: RuleProviderFormat,
) -> Result<bool, AppError> {
    match fs::symlink_metadata(working_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "Mihomo working directory must be a real directory, not a symlink or file",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(storage_io_error(error)),
    }

    let mut cursor = working_dir.to_path_buf();
    if let Some(parent) = rel_path.parent() {
        for component in parent.components() {
            let Component::Normal(segment) = component else {
                continue;
            };
            cursor.push(segment);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "rule-provider cache parent '{}' must be a real directory",
                                slash_path(parent)
                            ),
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(storage_io_error(error)),
            }
        }
    }

    let dest = working_dir.join(rel_path);
    match fs::symlink_metadata(&dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "rule-provider cache path '{}' must be a regular file, not a symlink or directory",
                        slash_path(rel_path)
                    ),
                ));
            }
            Ok(is_valid_cached_file(&dest, format))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(storage_io_error(error)),
    }
}

fn is_valid_cached_file(path: &Path, format: RuleProviderFormat) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
        return false;
    }

    match format {
        RuleProviderFormat::Mrs => {
            if meta.len() < MIN_MRS_CACHE_BYTES {
                return false;
            }
            let Ok(mut file) = fs::File::open(path) else {
                return false;
            };
            let mut magic = [0u8; 4];
            file.read_exact(&mut magic).is_ok() && magic == ZSTD_FRAME_MAGIC
        }
        RuleProviderFormat::Yaml => {
            if meta.len() > MAX_TEXT_CACHE_INSPECT_BYTES {
                return false;
            }
            let Ok(content) = fs::read_to_string(path) else {
                return false;
            };
            let cleaned = content.strip_prefix('\u{FEFF}').unwrap_or(&content);
            let Ok(parsed) = serde_yaml::from_str::<Value>(cleaned) else {
                return false;
            };
            parsed
                .as_mapping()
                .and_then(|map| map.get("payload"))
                .and_then(Value::as_sequence)
                .is_some_and(|seq| {
                    seq.iter()
                        .any(|item| item.as_str().is_some_and(|s| !s.trim().is_empty()))
                })
        }
        RuleProviderFormat::Text => {
            if meta.len() > MAX_TEXT_CACHE_INSPECT_BYTES {
                return false;
            }
            let Ok(content) = fs::read_to_string(path) else {
                return false;
            };
            let cleaned = content.strip_prefix('\u{FEFF}').unwrap_or(&content);
            let first_non_empty = cleaned.lines().map(str::trim).find(|line| !line.is_empty());
            let Some(first_line) = first_non_empty else {
                return false;
            };
            let lower = first_line.to_ascii_lowercase();
            if lower.starts_with("<!doctype")
                || lower.starts_with("<html")
                || lower.starts_with("<?xml")
            {
                return false;
            }
            cleaned.lines().map(str::trim).any(|line| {
                !line.is_empty()
                    && !line.starts_with('#')
                    && !line.starts_with("//")
                    && !line.starts_with(';')
            })
        }
    }
}

// -----------------------------------------------------------------------------
// Isolated temporary config builder
// -----------------------------------------------------------------------------

struct IsolatedReadinessConfig {
    yaml: String,
    sensitive_values: Vec<String>,
}

fn build_isolated_readiness_config(
    root: &Mapping,
    missing: &[HttpRuleProviderSpec],
    controller_addr: SocketAddr,
    secret: &str,
) -> Result<IsolatedReadinessConfig, AppError> {
    let (copied_proxies, copied_groups) = collect_required_static_outlets(root, missing)?;

    let mut sensitive_values = Vec::new();
    for proxy in &copied_proxies {
        collect_sensitive_yaml_values(proxy, &mut sensitive_values);
    }

    let mut providers_map = Mapping::new();
    let mut rules = Vec::with_capacity(missing.len() + 1);
    for spec in missing {
        collect_sensitive_provider_headers(&spec.isolated_mapping, &mut sensitive_values);
        providers_map.insert(
            yaml_key(&spec.name),
            Value::Mapping(spec.isolated_mapping.clone()),
        );
        rules.push(Value::String(format!("RULE-SET,{},REJECT", spec.name)));
    }
    rules.push(Value::String("MATCH,REJECT".to_owned()));

    let ipv6 = root.get("ipv6").and_then(Value::as_bool).unwrap_or(true);

    let mut dns = Mapping::new();
    dns.insert(yaml_key("enable"), Value::Bool(false));

    let mut tun = Mapping::new();
    tun.insert(yaml_key("enable"), Value::Bool(false));

    let mut profile = Mapping::new();
    profile.insert(yaml_key("store-selected"), Value::Bool(false));
    profile.insert(yaml_key("store-fake-ip"), Value::Bool(false));

    let mut isolated = Mapping::new();
    isolated.insert(yaml_key("mode"), Value::String("rule".to_owned()));
    isolated.insert(yaml_key("allow-lan"), Value::Bool(false));
    isolated.insert(
        yaml_key("bind-address"),
        Value::String("127.0.0.1".to_owned()),
    );
    isolated.insert(yaml_key("log-level"), Value::String("warning".to_owned()));
    isolated.insert(yaml_key("ipv6"), Value::Bool(ipv6));
    isolated.insert(yaml_key("geodata-mode"), Value::Bool(false));
    isolated.insert(
        yaml_key("external-controller"),
        Value::String(controller_addr.to_string()),
    );
    isolated.insert(yaml_key("secret"), Value::String(secret.to_owned()));
    isolated.insert(yaml_key("dns"), Value::Mapping(dns));
    isolated.insert(yaml_key("tun"), Value::Mapping(tun));
    isolated.insert(yaml_key("profile"), Value::Mapping(profile));

    if !copied_proxies.is_empty() {
        isolated.insert(yaml_key("proxies"), Value::Sequence(copied_proxies));
    }
    if !copied_groups.is_empty() {
        isolated.insert(yaml_key("proxy-groups"), Value::Sequence(copied_groups));
    }
    isolated.insert(yaml_key("rule-providers"), Value::Mapping(providers_map));
    isolated.insert(yaml_key("rules"), Value::Sequence(rules));

    let yaml = serde_yaml::to_string(&Value::Mapping(isolated)).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize isolated rule-readiness YAML: {error}"),
        )
    })?;

    Ok(IsolatedReadinessConfig {
        yaml,
        sensitive_values,
    })
}

fn collect_required_static_outlets(
    root: &Mapping,
    missing: &[HttpRuleProviderSpec],
) -> Result<(Vec<Value>, Vec<Value>), AppError> {
    let mut source_proxies_ordered: Vec<(String, Mapping)> = Vec::new();
    let mut proxy_index: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(proxies) = root.get("proxies").and_then(Value::as_sequence) {
        for item in proxies {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            let Some(name) = map
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let mut normalized = map.clone();
            crate::config::nodes::normalize_dialer_key(&mut normalized)?;
            let idx = source_proxies_ordered.len();
            proxy_index.entry(name.to_owned()).or_insert(idx);
            source_proxies_ordered.push((name.to_owned(), normalized));
        }
    }

    let mut source_groups_ordered: Vec<(String, Mapping)> = Vec::new();
    let mut group_index: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(groups) = root.get("proxy-groups").and_then(Value::as_sequence) {
        for item in groups {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            let Some(name) = map
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let idx = source_groups_ordered.len();
            group_index.entry(name.to_owned()).or_insert(idx);
            source_groups_ordered.push((name.to_owned(), map.clone()));
        }
    }

    let mut worklist = VecDeque::new();
    let mut visited = HashSet::new();
    let mut included_proxies = HashSet::new();
    let mut included_groups = HashSet::new();
    let mut include_all_static_proxies = false;

    for spec in missing {
        let Some(proxy_name) = spec.proxy.as_deref() else {
            continue;
        };
        if is_reserved_builtin_name(proxy_name) {
            if proxy_name.eq_ignore_ascii_case("GLOBAL") {
                include_all_static_proxies = true;
                for (group_name, group_map) in &source_groups_ordered {
                    if group_has_static_members(group_map, !source_proxies_ordered.is_empty()) {
                        worklist.push_back(group_name.clone());
                    }
                }
            }
            continue;
        }
        if !proxy_index.contains_key(proxy_name) && !group_index.contains_key(proxy_name) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "HTTP rule-provider '{}' references unknown proxy '{}'",
                    spec.name, proxy_name
                ),
            ));
        }
        worklist.push_back(proxy_name.to_owned());
    }

    while let Some(name) = worklist.pop_front() {
        if !visited.insert(name.clone()) || is_reserved_builtin_name(&name) {
            continue;
        }
        if let Some(&idx) = proxy_index.get(&name) {
            included_proxies.insert(name);
            let (_, ref map) = source_proxies_ordered[idx];
            if let Some(dialer) = map
                .get("dialer-proxy")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                worklist.push_back(dialer.to_owned());
            }
            continue;
        }
        if let Some(&idx) = group_index.get(&name) {
            let (_, ref map) = source_groups_ordered[idx];
            if !group_has_static_members(map, !source_proxies_ordered.is_empty()) {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "proxy-group '{name}' required for HTTP rule-provider download has no static proxies"
                    ),
                ));
            }
            included_groups.insert(name);
            let group_includes_all = map.get("include-all").and_then(Value::as_bool) == Some(true)
                || map.get("include-all-proxies").and_then(Value::as_bool) == Some(true);
            if group_includes_all {
                include_all_static_proxies = true;
            }
            if let Some(members) = map.get("proxies").and_then(Value::as_sequence) {
                for member in members {
                    if let Some(member_name) =
                        member.as_str().map(str::trim).filter(|s| !s.is_empty())
                    {
                        worklist.push_back(member_name.to_owned());
                    }
                }
            }
        }
    }

    if include_all_static_proxies {
        let mut extra_worklist = VecDeque::new();
        for (proxy_name, map) in &source_proxies_ordered {
            included_proxies.insert(proxy_name.clone());
            if let Some(dialer) = map
                .get("dialer-proxy")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !visited.contains(dialer)
            {
                extra_worklist.push_back(dialer.to_owned());
            }
        }
        while let Some(name) = extra_worklist.pop_front() {
            if !visited.insert(name.clone()) || is_reserved_builtin_name(&name) {
                continue;
            }
            if let Some(&idx) = group_index.get(&name) {
                let (_, ref map) = source_groups_ordered[idx];
                if group_has_static_members(map, !source_proxies_ordered.is_empty()) {
                    included_groups.insert(name);
                    if let Some(members) = map.get("proxies").and_then(Value::as_sequence) {
                        for member in members {
                            if let Some(member_name) =
                                member.as_str().map(str::trim).filter(|s| !s.is_empty())
                            {
                                extra_worklist.push_back(member_name.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }

    let copied_proxies: Vec<Value> = source_proxies_ordered
        .into_iter()
        .filter(|(name, _)| included_proxies.contains(name))
        .map(|(_, map)| Value::Mapping(map))
        .collect();

    let copied_groups: Vec<Value> = source_groups_ordered
        .into_iter()
        .filter(|(name, _)| included_groups.contains(name))
        .map(|(_, mut map)| {
            // Strip proxy-provider references so the isolated core never fetches
            // unrelated remote proxy-providers.
            map.remove("use");
            map.remove("include-all-providers");
            if map.get("include-all").and_then(Value::as_bool) == Some(true) {
                map.remove("include-all");
                map.insert(yaml_key("include-all-proxies"), Value::Bool(true));
            }
            Value::Mapping(map)
        })
        .collect();

    Ok((copied_proxies, copied_groups))
}

fn group_has_static_members(group: &Mapping, has_any_static_proxies: bool) -> bool {
    let has_explicit = group
        .get("proxies")
        .and_then(Value::as_sequence)
        .is_some_and(|seq| {
            seq.iter()
                .any(|item| item.as_str().is_some_and(|s| !s.trim().is_empty()))
        });
    if has_explicit {
        return true;
    }
    let includes_static = group.get("include-all").and_then(Value::as_bool) == Some(true)
        || group.get("include-all-proxies").and_then(Value::as_bool) == Some(true);
    includes_static && has_any_static_proxies
}

// -----------------------------------------------------------------------------
// Isolated core process & controller verification
// -----------------------------------------------------------------------------

struct PrivateTempDir(PathBuf);

impl PrivateTempDir {
    fn create() -> Result<Self, AppError> {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).map_err(entropy_error)?;
        let path = std::env::temp_dir().join(format!(
            "{TEMP_DIR_PREFIX}{}-{timestamp_ms}-{}",
            std::process::id(),
            hex::encode(nonce)
        ));
        create_private_dir_exact(&path).map_err(storage_io_error)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PrivateTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct IsolatedCoreProcess {
    child: Option<Child>,
    #[cfg(windows)]
    child_job: Option<super::WindowsProcessJob>,
    stdout_reader: Option<thread::JoinHandle<Vec<u8>>>,
    stderr_reader: Option<thread::JoinHandle<Vec<u8>>>,
}

impl IsolatedCoreProcess {
    fn spawn(
        binary: &Path,
        temp_working_dir: &Path,
        config_path: &Path,
        reserved_listener: TcpListener,
    ) -> Result<Self, AppError> {
        let mut command = Command::new(binary);
        super::add_mihomo_paths(&mut command, temp_working_dir, config_path);
        for key in super::probe::scrubbed_probe_env_keys(std::env::vars_os()) {
            command.env_remove(&key);
        }
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            command.env_remove(key);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        #[cfg(windows)]
        let job = super::WindowsProcessJob::create().map_err(super::core_io_error)?;

        drop(reserved_listener);

        let mut child = command.spawn().map_err(super::core_io_error)?;
        #[cfg(windows)]
        if let Err(error) = job.assign(&mut child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(super::core_io_error(error));
        }

        let stdout = child.stdout.take().expect("piped isolated core stdout");
        let stderr = child.stderr.take().expect("piped isolated core stderr");

        Ok(Self {
            child: Some(child),
            #[cfg(windows)]
            child_job: Some(job),
            stdout_reader: Some(spawn_bounded_reader(stdout)),
            stderr_reader: Some(spawn_bounded_reader(stderr)),
        })
    }

    fn check_exited(&mut self) -> Result<Option<std::process::ExitStatus>, AppError> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        #[cfg(unix)]
        {
            match super::watchdog::exited(child) {
                Ok(false) => Ok(None),
                Ok(true) => {
                    let _ = super::watchdog::kill_group(child);
                    let status = child.wait().map_err(super::core_io_error)?;
                    self.child = None;
                    Ok(Some(status))
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(None),
                Err(error) => Err(super::core_io_error(error)),
            }
        }
        #[cfg(not(unix))]
        {
            match child.try_wait().map_err(super::core_io_error)? {
                Some(status) => {
                    self.child = None;
                    #[cfg(windows)]
                    {
                        self.child_job = None;
                    }
                    Ok(Some(status))
                }
                None => Ok(None),
            }
        }
    }

    fn collect_redacted_output(&mut self, secret: &str, sensitive_values: &[String]) -> String {
        let stdout_bytes = self
            .stdout_reader
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let stderr_bytes = self
            .stderr_reader
            .take()
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        redact_process_output(&stdout_bytes, &stderr_bytes, secret, sensitive_values)
    }

    fn shutdown(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            {
                let _ = super::watchdog::kill_group(&child);
            }
            let _ = child.kill();
            #[cfg(windows)]
            {
                self.child_job = None;
            }
            let _ = child.wait();
        }
        #[cfg(windows)]
        {
            self.child_job = None;
        }
        if let Some(reader) = self.stdout_reader.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for IsolatedCoreProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Debug, Eq, PartialEq)]
enum ProvidersCheckState {
    AllReady,
    Pending(String),
    PermanentFailure(String),
}

fn poll_providers_until_ready(
    process: &mut IsolatedCoreProcess,
    controller_addr: SocketAddr,
    secret: &str,
    missing: &[HttpRuleProviderSpec],
    temp_working_dir: &Path,
    timeout: Duration,
    sensitive_values: &[String],
) -> Result<(), AppError> {
    let deadline = Instant::now() + timeout;
    let mut last_pending: Option<String> = None;

    loop {
        if let Some(status) = process.check_exited()? {
            let detail = process.collect_redacted_output(secret, sensitive_values);
            let message = if detail.is_empty() {
                format!("isolated Mihomo core exited prematurely ({status})")
            } else {
                format!("isolated Mihomo core exited prematurely ({status}): {detail}")
            };
            return Err(super::core_error(message));
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            process.shutdown();
            let detail = process.collect_redacted_output(secret, sensitive_values);
            let summary = last_pending.unwrap_or_else(|| {
                "isolated Mihomo controller did not become reachable".to_owned()
            });
            let message = if detail.is_empty() {
                format!(
                    "HTTP rule-provider readiness timed out after {}ms ({summary})",
                    timeout.as_millis()
                )
            } else {
                format!(
                    "HTTP rule-provider readiness timed out after {}ms ({summary}): {detail}",
                    timeout.as_millis()
                )
            };
            return Err(AppError::new(ErrorCode::RequestTimeout, message));
        }

        let req_timeout = remaining.min(CONTROLLER_REQUEST_TIMEOUT);
        let mut transport = TcpControllerTransport::new(controller_addr, secret, req_timeout)?;
        match transport.send(ControllerRequest {
            method: "GET",
            path: "/providers/rules".to_owned(),
            body: None,
            response_timeout: Some(req_timeout),
        }) {
            Ok(response) if response.status == 401 || response.status == 403 => {
                return Err(super::core_error(format!(
                    "isolated Mihomo controller rejected /providers/rules authorization (HTTP {})",
                    response.status
                )));
            }
            Ok(response) if response.status == 200 => {
                match evaluate_providers_response(&response.body, missing, temp_working_dir) {
                    ProvidersCheckState::AllReady => return Ok(()),
                    ProvidersCheckState::PermanentFailure(reason) => {
                        process.shutdown();
                        let detail = process.collect_redacted_output(secret, sensitive_values);
                        let message = if detail.is_empty() {
                            format!("HTTP rule-provider readiness failed: {reason}")
                        } else {
                            format!("HTTP rule-provider readiness failed: {reason} ({detail})")
                        };
                        return Err(AppError::new(ErrorCode::ValidationFailed, message));
                    }
                    ProvidersCheckState::Pending(summary) => {
                        last_pending = Some(summary);
                    }
                }
            }
            Ok(response) => {
                last_pending = Some(format!(
                    "/providers/rules returned HTTP {}",
                    response.status
                ));
            }
            Err(_) => {
                if last_pending.is_none() {
                    last_pending = Some("waiting for isolated Mihomo controller".to_owned());
                }
            }
        }

        let sleep_for = deadline
            .saturating_duration_since(Instant::now())
            .min(POLL_INTERVAL);
        if !sleep_for.is_zero() {
            thread::sleep(sleep_for);
        }
    }
}

fn evaluate_providers_response(
    body: &str,
    missing: &[HttpRuleProviderSpec],
    temp_working_dir: &Path,
) -> ProvidersCheckState {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return ProvidersCheckState::PermanentFailure(
            "invalid JSON returned from /providers/rules".to_owned(),
        );
    };
    let Some(providers) = json.get("providers").and_then(serde_json::Value::as_object) else {
        return ProvidersCheckState::PermanentFailure(
            "/providers/rules response missing 'providers' object".to_owned(),
        );
    };

    let mut pending_reasons = Vec::new();
    let mut permanent_empty = Vec::new();

    for spec in missing {
        let Some(entry) = providers.get(&spec.name) else {
            pending_reasons.push(format!("'{}' missing from /providers/rules", spec.name));
            continue;
        };

        let rule_count = entry
            .get("ruleCount")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let updated_at = entry
            .get("updatedAt")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or("");

        if rule_count == 0 {
            if has_nonzero_updated_at(updated_at) {
                permanent_empty.push(format!("'{}' loaded 0 rules", spec.name));
            } else {
                pending_reasons.push(format!("'{}' has ruleCount=0", spec.name));
            }
            continue;
        }

        let temp_file = temp_working_dir.join(&spec.rel_path);
        if !is_valid_cached_file(&temp_file, spec.format) {
            pending_reasons.push(format!(
                "'{}' cache file '{}' is missing or invalid",
                spec.name,
                slash_path(&spec.rel_path)
            ));
        }
    }

    if !permanent_empty.is_empty() {
        return ProvidersCheckState::PermanentFailure(permanent_empty.join("; "));
    }
    if pending_reasons.is_empty() {
        ProvidersCheckState::AllReady
    } else {
        ProvidersCheckState::Pending(pending_reasons.join("; "))
    }
}

fn has_nonzero_updated_at(updated_at: &str) -> bool {
    !updated_at.is_empty() && !updated_at.starts_with("0001-01-01")
}

// -----------------------------------------------------------------------------
// Atomic cache promotion into production working_dir
// -----------------------------------------------------------------------------

struct StagedPromotions {
    entries: Vec<(PathBuf, PathBuf)>,
}

impl StagedPromotions {
    fn new(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, staged: PathBuf, dest: PathBuf) {
        self.entries.push((staged, dest));
    }

    fn commit(mut self) -> io::Result<()> {
        for (staged, dest) in self.entries.drain(..) {
            if let Err(error) = fs::rename(&staged, &dest) {
                let _ = fs::remove_file(&staged);
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for StagedPromotions {
    fn drop(&mut self) {
        for (staged, _) in self.entries.drain(..) {
            let _ = fs::remove_file(&staged);
        }
    }
}

fn promote_cache_files(
    temp_working_dir: &Path,
    working_dir: &Path,
    missing: &[HttpRuleProviderSpec],
) -> Result<(), AppError> {
    ensure_safe_working_dir(working_dir)?;

    let mut staged = StagedPromotions::new(missing.len());
    for spec in missing {
        let src = temp_working_dir.join(&spec.rel_path);
        if !is_valid_cached_file(&src, spec.format) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "HTTP rule-provider '{}' did not produce a valid cache file at '{}'",
                    spec.name,
                    slash_path(&spec.rel_path)
                ),
            ));
        }

        ensure_safe_production_dest(working_dir, &spec.rel_path)?;
        let dest = working_dir.join(&spec.rel_path);
        let staged_path = stage_copy_private(&src, &dest).map_err(storage_io_error)?;
        staged.push(staged_path, dest);
    }

    staged.commit().map_err(storage_io_error)
}

fn ensure_safe_working_dir(working_dir: &Path) -> Result<(), AppError> {
    match fs::symlink_metadata(working_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "Mihomo working directory must be a real directory, not a symlink or file",
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            crate::config::DataPaths::ensure_private_dir(working_dir).map_err(storage_io_error)
        }
        Err(error) => Err(storage_io_error(error)),
    }
}

fn ensure_safe_production_dest(working_dir: &Path, rel_path: &Path) -> Result<(), AppError> {
    let mut cursor = working_dir.to_path_buf();
    if let Some(parent) = rel_path.parent() {
        for component in parent.components() {
            let Component::Normal(segment) = component else {
                continue;
            };
            cursor.push(segment);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "rule-provider cache directory '{}' must be a real directory",
                                slash_path(parent)
                            ),
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    create_private_dir_exact(&cursor).map_err(storage_io_error)?;
                }
                Err(error) => return Err(storage_io_error(error)),
            }
        }
    }

    let dest = working_dir.join(rel_path);
    match fs::symlink_metadata(&dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "rule-provider cache destination '{}' must not be a symlink or directory",
                        slash_path(rel_path)
                    ),
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(storage_io_error(error)),
    }
}

fn prepare_temp_provider_parent(temp_dir: &Path, rel_path: &Path) -> Result<(), AppError> {
    let Some(parent) = rel_path.parent() else {
        return Ok(());
    };
    let mut cursor = temp_dir.to_path_buf();
    for component in parent.components() {
        let Component::Normal(segment) = component else {
            continue;
        };
        cursor.push(segment);
        if !cursor.exists() {
            create_private_dir_exact(&cursor).map_err(storage_io_error)?;
        }
    }
    Ok(())
}

fn stage_copy_private(src: &Path, dest: &Path) -> io::Result<PathBuf> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let mut temp_name = dest.as_os_str().to_os_string();
    temp_name.push(format!(".{}.tmp", hex::encode(nonce)));
    let staged = PathBuf::from(temp_name);

    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let result = (|| {
        let mut reader = fs::File::open(src)?;
        let mut writer = options.open(&staged)?;
        io::copy(&mut reader, &mut writer)?;
        writer.sync_all()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    Ok(staged)
}

// -----------------------------------------------------------------------------
// Low-level utilities & credential redaction
// -----------------------------------------------------------------------------

fn yaml_key(key: &str) -> Value {
    Value::String(key.to_owned())
}

fn is_reserved_builtin_name(name: &str) -> bool {
    RESERVED_BUILTIN_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
}

fn reserve_loopback_controller_addr() -> Result<(TcpListener, SocketAddr), AppError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(super::core_io_error)?;
    let addr = listener.local_addr().map_err(super::core_io_error)?;
    Ok((listener, addr))
}

fn generate_controller_secret() -> Result<String, AppError> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(entropy_error)?;
    Ok(hex::encode(bytes))
}

fn create_private_dir_exact(path: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(format!(".{}.tmp", hex::encode(nonce)));
    let temporary = PathBuf::from(temp_name);

    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn spawn_bounded_reader<R>(mut reader: R) -> thread::JoinHandle<Vec<u8>>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = reader
            .by_ref()
            .take(MAX_OUTPUT_BYTES as u64)
            .read_to_end(&mut bytes);
        let _ = io::copy(&mut reader, &mut io::sink());
        bytes
    })
}

fn is_sensitive_key(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "password"
            | "uuid"
            | "private-key"
            | "obfs-password"
            | "token"
            | "auth"
            | "auth-str"
            | "secret"
            | "authorization"
            | "cookie"
            | "psk"
            | "pre-shared-key"
            | "api-key"
            | "x-api-key"
    )
}

fn collect_sensitive_yaml_values(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Mapping(map) => {
            for (k, v) in map {
                if let Some(key_str) = k.as_str()
                    && is_sensitive_key(key_str)
                {
                    collect_string_leaves(v, out);
                    continue;
                }
                collect_sensitive_yaml_values(v, out);
            }
        }
        Value::Sequence(seq) => {
            for item in seq {
                collect_sensitive_yaml_values(item, out);
            }
        }
        _ => {}
    }
}

fn collect_sensitive_provider_headers(provider_map: &Mapping, out: &mut Vec<String>) {
    let Some(headers) = provider_map.get("header").and_then(Value::as_mapping) else {
        return;
    };
    for (k, v) in headers {
        let Some(key_str) = k.as_str() else {
            continue;
        };
        let lower = key_str.trim().to_ascii_lowercase();
        if lower.contains("auth")
            || lower.contains("token")
            || lower.contains("secret")
            || lower.contains("key")
            || lower.contains("cookie")
            || lower.contains("pass")
        {
            collect_string_leaves(v, out);
        }
    }
}

fn collect_string_leaves(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) if !s.is_empty() => out.push(s.clone()),
        Value::Sequence(seq) => {
            for item in seq {
                collect_string_leaves(item, out);
            }
        }
        Value::Mapping(map) => {
            for v in map.values() {
                collect_string_leaves(v, out);
            }
        }
        _ => {}
    }
}

fn redact_process_output(
    stdout_bytes: &[u8],
    stderr_bytes: &[u8],
    secret: &str,
    sensitive_values: &[String],
) -> String {
    let stdout = String::from_utf8_lossy(stdout_bytes);
    let stderr = String::from_utf8_lossy(stderr_bytes);
    let combined = match (stdout.trim(), stderr.trim()) {
        ("", "") => return String::new(),
        (out, "") => out.to_owned(),
        ("", err) => err.to_owned(),
        (out, err) => format!("{err}\n{out}"),
    };
    let refs: Vec<&str> = sensitive_values.iter().map(String::as_str).collect();
    // Always redact before truncating so partial credentials cannot survive.
    let redacted = crate::application::redact_sensitive_text(&combined, secret, &refs).into_owned();
    if redacted.chars().count() <= MAX_ERROR_DETAIL_CHARS {
        redacted
    } else {
        let truncated: String = redacted.chars().take(MAX_ERROR_DETAIL_CHARS).collect();
        format!("{truncated}...")
    }
}

fn entropy_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(
        ErrorCode::PlatformFailed,
        format!("failed to generate random entropy for rule-provider readiness: {error}"),
    )
}

fn storage_io_error(error: io::Error) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir().join(format!(
                "verge-rule-ready-test-{label}-{}-{}",
                std::process::id(),
                hex::encode(nonce)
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

    fn valid_mrs_bytes() -> Vec<u8> {
        vec![0x28, 0xB5, 0x2F, 0xFD, 0x20, 0x00, 0x01, 0x00, 0x00]
    }

    #[test]
    fn skips_unreferenced_and_non_http_rule_providers() {
        let dir = TestDir::new("skip-unreferenced");
        let missing_binary = dir.0.join("does-not-exist-mihomo");
        let yaml = r#"
mode: rule
rule-providers:
  unused_http:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/unused.mrs
    path: ./rulesets/unused.mrs
  local_file:
    type: file
    behavior: domain
    path: ./rulesets/local.yaml
  inline_set:
    type: inline
    behavior: domain
    payload:
      - "+.example.com"
rules:
  - RULE-SET,local_file,DIRECT
  - RULE-SET,inline_set,DIRECT
  - MATCH,DIRECT
"#;
        ensure_ready(&missing_binary, &dir.0, yaml).unwrap();
    }

    #[test]
    fn uses_valid_local_cache_across_formats_and_logical_sub_rules() {
        let dir = TestDir::new("cache-hit");
        let missing_binary = dir.0.join("does-not-exist-mihomo");
        let rulesets = dir.0.join("rulesets");
        fs::create_dir_all(&rulesets).unwrap();
        fs::write(rulesets.join("cn.mrs"), valid_mrs_bytes()).unwrap();
        fs::write(rulesets.join("ai.yaml"), "payload:\n  - '+.openai.com'\n").unwrap();
        fs::write(rulesets.join("ads.txt"), "# comment\n+.ads.example.com\n").unwrap();

        let yaml = r#"
mode: rule
rule-providers:
  cn_domain:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/cn.mrs
    path: ./rulesets/cn.mrs
  ai_domain:
    type: http
    behavior: domain
    format: yaml
    url: https://example.com/ai.yaml
    path: ./rulesets/ai.yaml
  ads_text:
    type: http
    behavior: domain
    format: text
    url: https://example.com/ads.txt
    path: rulesets/ads.txt
sub-rules:
  nested_sub:
    - RULE-SET,ads_text,REJECT
rules:
  - AND,((RULE-SET,cn_domain),(NOT,((RULE-SET,ai_domain)))),DIRECT
  - SUB-RULE,(NETWORK,tcp),nested_sub
  - MATCH,DIRECT
"#;
        ensure_ready(&missing_binary, &dir.0, yaml).unwrap();
    }

    #[test]
    fn rejects_invalid_or_corrupt_local_cache_files() {
        let dir = TestDir::new("invalid-cache");
        let empty_mrs = dir.0.join("empty.mrs");
        fs::write(&empty_mrs, b"").unwrap();
        assert!(!is_valid_cached_file(&empty_mrs, RuleProviderFormat::Mrs));

        let html_mrs = dir.0.join("html.mrs");
        fs::write(&html_mrs, b"<!DOCTYPE html><html>404</html>").unwrap();
        assert!(!is_valid_cached_file(&html_mrs, RuleProviderFormat::Mrs));

        let empty_yaml = dir.0.join("empty.yaml");
        fs::write(&empty_yaml, "payload: []\n").unwrap();
        assert!(!is_valid_cached_file(&empty_yaml, RuleProviderFormat::Yaml));

        let html_text = dir.0.join("html.txt");
        fs::write(&html_text, "<!DOCTYPE html><html><body>502</body></html>").unwrap();
        assert!(!is_valid_cached_file(&html_text, RuleProviderFormat::Text));

        let comments_only = dir.0.join("comments.txt");
        fs::write(&comments_only, "# header\n// still comment\n   \n").unwrap();
        assert!(!is_valid_cached_file(
            &comments_only,
            RuleProviderFormat::Text
        ));
    }

    #[test]
    fn isolated_config_copies_required_static_closure_and_enforces_isolation() {
        let dir = TestDir::new("isolated-yaml");
        let yaml = r#"
mixed-port: 7897
port: 7890
socks-port: 7891
external-controller: 127.0.0.1:9090
external-controller-unix: /tmp/prod.sock
secret: prod-secret
tun:
  enable: true
  device: utun199
dns:
  enable: true
  listen: 127.0.0.1:1053
proxies:
  - name: Relay
    type: socks5
    server: 198.51.100.1
    port: 1080
    password: relay-secret-value
  - name: HK-01
    type: vless
    server: 203.0.113.10
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    dialer_proxy: Relay
  - name: Unused-US
    type: socks5
    server: 203.0.113.20
    port: 1080
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - Auto
      - HK-01
    use:
      - remote-sub
  - name: Auto
    type: url-test
    proxies:
      - HK-01
    url: https://www.gstatic.com/generate_204
    interval: 300
  - name: Unused-Group
    type: select
    proxies:
      - Unused-US
rule-providers:
  cn_domain:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/cn.mrs
    path: ./rulesets/cn.mrs
    proxy: Proxy
    header:
      Authorization:
        - Bearer provider-header-secret
      User-Agent:
        - clash-verge
  unused_http:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/unused.mrs
    path: ./rulesets/unused.mrs
rules:
  - RULE-SET,cn_domain,DIRECT
  - MATCH,Proxy
"#;
        let root: Value = serde_yaml::from_str(yaml).unwrap();
        let root_map = root.as_mapping().unwrap();
        let specs = extract_referenced_http_providers(root_map, &dir.0).unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "cn_domain");
        assert_eq!(specs[0].rel_path, PathBuf::from("rulesets/cn.mrs"));
        assert_eq!(specs[0].proxy.as_deref(), Some("Proxy"));

        let addr: SocketAddr = "127.0.0.1:45123".parse().unwrap();
        let isolated =
            build_isolated_readiness_config(root_map, &specs, addr, "ephemeral-secret").unwrap();
        let parsed: Value = serde_yaml::from_str(&isolated.yaml).unwrap();

        // Strict isolation checks
        assert_eq!(parsed["external-controller"], "127.0.0.1:45123");
        assert_eq!(parsed["secret"], "ephemeral-secret");
        assert_eq!(parsed["allow-lan"], false);
        assert_eq!(parsed["geodata-mode"], false);
        assert_eq!(parsed["tun"]["enable"], false);
        assert_eq!(parsed["dns"]["enable"], false);
        assert_eq!(parsed["profile"]["store-selected"], false);
        assert_eq!(parsed["profile"]["store-fake-ip"], false);
        for forbidden in [
            "mixed-port",
            "port",
            "socks-port",
            "redir-port",
            "tproxy-port",
            "listeners",
            "external-controller-unix",
            "external-controller-pipe",
            "external-controller-tls",
            "proxy-providers",
        ] {
            assert!(
                parsed.get(forbidden).is_none(),
                "isolated YAML must not contain '{forbidden}'"
            );
        }

        // Only required static proxies & groups copied in original order
        let proxy_names: Vec<&str> = parsed["proxies"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(proxy_names, vec!["Relay", "HK-01"]);
        assert_eq!(parsed["proxies"][1]["dialer-proxy"], "Relay");

        let group_names: Vec<&str> = parsed["proxy-groups"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(group_names, vec!["Proxy", "Auto"]);
        assert!(parsed["proxy-groups"][0].get("use").is_none());

        // Provider proxy outlet & relative path preserved
        assert_eq!(parsed["rule-providers"]["cn_domain"]["proxy"], "Proxy");
        assert_eq!(
            parsed["rule-providers"]["cn_domain"]["path"],
            "./rulesets/cn.mrs"
        );
        assert!(parsed["rule-providers"].get("unused_http").is_none());

        // Credentials collected for redaction
        assert!(
            isolated
                .sensitive_values
                .iter()
                .any(|v| v == "relay-secret-value")
        );
        assert!(
            isolated
                .sensitive_values
                .iter()
                .any(|v| v == "11111111-2222-3333-4444-555555555555")
        );
        assert!(
            isolated
                .sensitive_values
                .iter()
                .any(|v| v == "Bearer provider-header-secret")
        );
    }

    #[test]
    fn rejects_path_traversal_protected_files_and_duplicate_paths() {
        let dir = TestDir::new("bad-paths");
        for bad_path in [
            "../escape.mrs",
            "/etc/passwd",
            "cache.db",
            "config.yaml",
            ".",
        ] {
            let err = normalize_provider_rel_path(&dir.0, bad_path, "p").unwrap_err();
            assert_eq!(err.code, ErrorCode::ValidationFailed, "path: {bad_path}");
        }

        let yaml = r#"
rule-providers:
  a:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/a.mrs
    path: ./rulesets/same.mrs
  b:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/b.mrs
    path: rulesets/same.mrs
rules:
  - RULE-SET,a,DIRECT
  - RULE-SET,b,DIRECT
"#;
        let root: Value = serde_yaml::from_str(yaml).unwrap();
        let err =
            extract_referenced_http_providers(root.as_mapping().unwrap(), &dir.0).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
    }

    #[test]
    fn evaluates_rule_count_and_promotes_cache_atomically_without_touching_cache_db() {
        let prod_dir = TestDir::new("promote-prod");
        let temp_dir = TestDir::new("promote-temp");
        let prod_cache_db = prod_dir.0.join("cache.db");
        fs::write(&prod_cache_db, b"prod-cache-db-sentinel").unwrap();

        let spec = HttpRuleProviderSpec {
            name: "cn_domain".to_owned(),
            rel_path: PathBuf::from("rulesets/cn.mrs"),
            format: RuleProviderFormat::Mrs,
            proxy: None,
            isolated_mapping: Mapping::new(),
        };
        let specs = vec![spec];

        // Missing from /providers/rules -> Pending
        assert!(matches!(
            evaluate_providers_response(r#"{"providers":{}}"#, &specs, &temp_dir.0),
            ProvidersCheckState::Pending(_)
        ));

        // ruleCount=0 with zero updatedAt -> Pending
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":0,"updatedAt":"0001-01-01T00:00:00Z"}}}"#,
                &specs,
                &temp_dir.0
            ),
            ProvidersCheckState::Pending(_)
        ));

        // ruleCount=0 with non-zero updatedAt -> PermanentFailure
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":0,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                &specs,
                &temp_dir.0
            ),
            ProvidersCheckState::PermanentFailure(_)
        ));

        // ruleCount > 0 but missing temp cache file -> Pending
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":12,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                &specs,
                &temp_dir.0
            ),
            ProvidersCheckState::Pending(_)
        ));

        // Write valid temp cache file -> AllReady
        fs::create_dir_all(temp_dir.0.join("rulesets")).unwrap();
        fs::write(temp_dir.0.join("rulesets/cn.mrs"), valid_mrs_bytes()).unwrap();
        assert_eq!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":12,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                &specs,
                &temp_dir.0
            ),
            ProvidersCheckState::AllReady
        );

        // Atomic promotion into production rulesets/
        promote_cache_files(&temp_dir.0, &prod_dir.0, &specs).unwrap();
        let promoted = prod_dir.0.join("rulesets/cn.mrs");
        assert_eq!(fs::read(&promoted).unwrap(), valid_mrs_bytes());
        assert_eq!(fs::read(&prod_cache_db).unwrap(), b"prod-cache-db-sentinel");

        // No leftover .tmp files in production rulesets/
        let entries: Vec<_> = fs::read_dir(prod_dir.0.join("rulesets"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&promoted).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn poll_verifies_bearer_secret_over_loopback_controller() {
        let temp_dir = TestDir::new("poll-loopback");
        fs::create_dir_all(temp_dir.0.join("rulesets")).unwrap();
        fs::write(temp_dir.0.join("rulesets/cn.mrs"), valid_mrs_bytes()).unwrap();

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_secret = "test-random-controller-secret";
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut chunk = [0u8; 256];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&chunk[..n]);
            }
            let req_text = String::from_utf8_lossy(&req);
            assert!(req_text.starts_with("GET /providers/rules HTTP/1.1\r\n"));
            assert!(req_text.contains(&format!("Authorization: Bearer {expected_secret}")));
            let body =
                r#"{"providers":{"cn_domain":{"ruleCount":7,"updatedAt":"2026-12-29T15:00:00Z"}}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });

        let specs = vec![HttpRuleProviderSpec {
            name: "cn_domain".to_owned(),
            rel_path: PathBuf::from("rulesets/cn.mrs"),
            format: RuleProviderFormat::Mrs,
            proxy: None,
            isolated_mapping: Mapping::new(),
        }];
        let mut dummy_process = IsolatedCoreProcess {
            child: None,
            #[cfg(windows)]
            child_job: None,
            stdout_reader: None,
            stderr_reader: None,
        };
        poll_providers_until_ready(
            &mut dummy_process,
            addr,
            expected_secret,
            &specs,
            &temp_dir.0,
            Duration::from_secs(2),
            &[],
        )
        .unwrap();
        server.join().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn isolated_spawn_scrubs_env_uses_private_perms_redacts_secrets_and_cleans_up() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TestDir::new("spawn-hygiene");
        let prod_dir = dir.0.join("prod");
        fs::create_dir_all(&prod_dir).unwrap();
        let prod_cache_db = prod_dir.join("cache.db");
        fs::write(&prod_cache_db, b"untouched").unwrap();

        let report_file = dir.0.join("report.txt");
        let script = dir.0.join("fake-mihomo.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 d_arg=''\n\
                 f_arg=''\n\
                 while [ $# -gt 0 ]; do\n\
                   case \"$1\" in\n\
                     -d) d_arg=\"$2\"; shift 2 ;;\n\
                     -f) f_arg=\"$2\"; shift 2 ;;\n\
                     *) shift ;;\n\
                   esac\n\
                 done\n\
                 secret_val=$(sed -n 's/^secret: //p' \"$f_arg\" | head -n 1 | tr -d \"'\\\" \")\n\
                 printf 'D=%s\\nF=%s\\nHTTP_PROXY=%s\\nSECRET=%s\\n' \"$d_arg\" \"$f_arg\" \"${{HTTP_PROXY:-}}\" \"$secret_val\" > '{}'\n\
                 printf 'boom %s super-secret-proxy-pw https://user:pw@example.com/a?token=tok123\\n' \"$secret_val\" >&2\n\
                 exit 1\n",
                report_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let yaml = r#"
proxies:
  - name: NodeA
    type: socks5
    server: 198.51.100.1
    port: 1080
    password: super-secret-proxy-pw
rule-providers:
  cn_domain:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/cn.mrs
    path: ./rulesets/cn.mrs
    proxy: NodeA
rules:
  - RULE-SET,cn_domain,DIRECT
  - MATCH,NodeA
"#;

        let err = ensure_ready_with_timeout(&script, &prod_dir, yaml, Duration::from_secs(3))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);

        let report = fs::read_to_string(&report_file).unwrap();
        let d_line = report.lines().find_map(|l| l.strip_prefix("D=")).unwrap();
        let f_line = report.lines().find_map(|l| l.strip_prefix("F=")).unwrap();
        let proxy_line = report
            .lines()
            .find_map(|l| l.strip_prefix("HTTP_PROXY="))
            .unwrap();
        let secret_val = report
            .lines()
            .find_map(|l| l.strip_prefix("SECRET="))
            .unwrap();

        assert!(!secret_val.is_empty());
        assert!(!err.message.contains(secret_val));
        assert!(!err.message.contains("super-secret-proxy-pw"));
        assert!(!err.message.contains("tok123"));
        assert!(!err.message.contains("user:pw@"));
        assert!(err.message.contains("[REDACTED_SECRET]"));
        assert!(err.message.contains("[REDACTED]"));

        assert_ne!(Path::new(d_line), prod_dir.as_path());
        assert_eq!(proxy_line, "");
        // RAII cleaned up the temporary working directory and private config.
        assert!(!Path::new(d_line).exists());
        assert!(!Path::new(f_line).exists());
        // Production cache.db and rulesets/ were never modified.
        assert_eq!(fs::read(&prod_cache_db).unwrap(), b"untouched");
        assert!(!prod_dir.join("rulesets").exists());

        // Verify private directory (0700) and private file (0600) helpers directly.
        let priv_dir = dir.0.join("priv-dir");
        create_private_dir_exact(&priv_dir).unwrap();
        assert_eq!(
            fs::metadata(&priv_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let priv_file = priv_dir.join("config.yaml");
        atomic_write_private(&priv_file, b"mode: rule\n").unwrap();
        assert_eq!(
            fs::metadata(&priv_file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    #[cfg(unix)]
    fn promotion_rejects_symlink_destination_without_modifying_target() {
        use std::os::unix::fs::symlink;

        let prod_dir = TestDir::new("symlink-prod");
        let temp_dir = TestDir::new("symlink-temp");
        let outside = TestDir::new("symlink-outside");
        let victim = outside.0.join("victim.mrs");
        fs::write(&victim, b"original-victim").unwrap();

        fs::create_dir_all(prod_dir.0.join("rulesets")).unwrap();
        symlink(&victim, prod_dir.0.join("rulesets/cn.mrs")).unwrap();
        fs::create_dir_all(temp_dir.0.join("rulesets")).unwrap();
        fs::write(temp_dir.0.join("rulesets/cn.mrs"), valid_mrs_bytes()).unwrap();

        let specs = vec![HttpRuleProviderSpec {
            name: "cn_domain".to_owned(),
            rel_path: PathBuf::from("rulesets/cn.mrs"),
            format: RuleProviderFormat::Mrs,
            proxy: None,
            isolated_mapping: Mapping::new(),
        }];
        let err = promote_cache_files(&temp_dir.0, &prod_dir.0, &specs).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert_eq!(fs::read(&victim).unwrap(), b"original-victim");
    }

    #[test]
    #[cfg(unix)]
    fn timeout_kills_process_group_and_removes_temp_dir() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TestDir::new("spawn-timeout");
        let prod_dir = dir.0.join("prod");
        fs::create_dir_all(&prod_dir).unwrap();
        let pid_file = dir.0.join("child.pid");
        let temp_marker = dir.0.join("temp.path");
        let script = dir.0.join("hanging-mihomo.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
                 printf '%s\\n' \"$2\" > '{}'\n\
                 printf '%s\\n' $$ > '{}'\n\
                 /bin/sleep 60 &\n\
                 wait\n",
                temp_marker.display(),
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let yaml = r#"
rule-providers:
  cn_domain:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/cn.mrs
    path: ./rulesets/cn.mrs
rules:
  - RULE-SET,cn_domain,DIRECT
  - MATCH,DIRECT
"#;

        let err = ensure_ready_with_timeout(&script, &prod_dir, yaml, Duration::from_secs(1))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::RequestTimeout);

        let pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);

        let used_temp = fs::read_to_string(&temp_marker).unwrap();
        assert!(!Path::new(used_temp.trim()).exists());
    }
}
