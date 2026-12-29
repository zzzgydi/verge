//! Isolated Mihomo-native `rule-provider` readiness verifier.
//!
//! Ensures every `rule-provider` (`type: http`, `type: file`, or `type: inline`)
//! actually referenced by a candidate runtime YAML loads a non-empty rule set
//! (`ruleCount > 0`) inside an isolated temporary `verge-mihomo` process before
//! activating the profile.
//!
//! Key invariants:
//! - Only `rule-providers` actually referenced by `rules` (including logical
//!   rules and reachable `sub-rules`) are checked; when none are referenced,
//!   returns `Ok(())` without spawning Mihomo.
//! - Readiness always depends on Mihomo's native rule parsing and reported
//!   `GET /providers/rules` (`ruleCount > 0`) rather than custom Rust rule/MRS
//!   parsers. This prevents truncated MRS files with valid Zstd headers, empty
//!   `file` providers, invalid classical `inline` entries (e.g. `BOGUS,x`), or
//!   native YAML `rules:` payloads from being misclassified.
//! - Existing production HTTP cache files and `file` provider sources are copied
//!   into the isolated temporary working directory before spawning Mihomo:
//!   - Valid existing HTTP caches are loaded directly by Mihomo without
//!     re-downloading and are NOT re-promoted into production if unchanged.
//!   - Missing or corrupt HTTP caches fall back to Mihomo's native remote HTTP
//!     fetch (never a custom downloader) and are atomically promoted into
//!     production `working_dir` once after the isolated core exits.
//!   - `file` providers are validated read-only from their staged copy and are
//!     never modified or promoted back into production.
//! - Polling only queries the native loopback controller (`GET /providers/rules`)
//!   with bounded timeouts and never re-parses cache files in a loop.
//! - Isolated config never enables system proxy, TUN, DNS listener, production
//!   proxy ports, or reads/writes production `cache.db`.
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
use sha2::{Digest, Sha256};

use super::{ControllerRequest, ControllerTransport, TcpControllerTransport};
use crate::domain::{AppError, ErrorCode};

pub(crate) const DEFAULT_READINESS_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const CONTROLLER_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OUTPUT_BYTES: usize = 16 * 1024;
const MAX_ERROR_DETAIL_CHARS: usize = 1024;
const MAX_RULE_EXPR_DEPTH: usize = 32;
const TEMP_DIR_PREFIX: &str = "verge-rule-ready-";
const HASHED_RULES_DIR: &str = "rules";

const RESERVED_BUILTIN_NAMES: [&str; 6] = [
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "PASS",
    "COMPATIBLE",
    "GLOBAL",
];

/// Ensures every `rule-provider` (`http`, `file`, `inline`) actually referenced
/// by `yaml` is natively loadable by Mihomo with `ruleCount > 0` under an
/// isolated temporary working directory.
///
/// For `http` providers, any existing local cache under `working_dir` is staged
/// into the isolated working directory so Mihomo verifies it natively without
/// unnecessary re-downloads; only newly downloaded or repaired HTTP cache files
/// are atomically promoted back into `working_dir` once after verification.
#[cfg(test)]
pub(crate) fn ensure_ready(binary: &Path, working_dir: &Path, yaml: &str) -> Result<(), AppError> {
    ensure_ready_with_timeout(binary, working_dir, yaml, DEFAULT_READINESS_TIMEOUT)
}

#[cfg(test)]
fn ensure_ready_with_timeout(
    binary: &Path,
    working_dir: &Path,
    yaml: &str,
    timeout: Duration,
) -> Result<(), AppError> {
    check(
        binary,
        working_dir,
        yaml,
        timeout,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub(crate) fn check(
    binary: &Path,
    working_dir: &Path,
    yaml: &str,
    timeout: Duration,
    cancelled: &std::sync::atomic::AtomicBool,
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

    let referenced = extract_referenced_rule_providers(root_map, working_dir)?;
    if referenced.is_empty() {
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
    let isolated =
        build_isolated_readiness_config(root_map, &referenced, controller_addr, &secret)?;

    let temp_dir = PrivateTempDir::create()?;
    let seeded_http_digests =
        stage_existing_provider_files(working_dir, temp_dir.path(), &referenced)?;

    let config_path = temp_dir.path().join("config.yaml");
    atomic_write_private(&config_path, isolated.yaml.as_bytes()).map_err(storage_io_error)?;

    let mut process =
        IsolatedCoreProcess::spawn(binary, temp_dir.path(), &config_path, reserved_listener)?;

    let ready_result = poll_providers_until_ready(
        &mut process,
        controller_addr,
        &secret,
        &referenced,
        &seeded_http_digests,
        timeout,
        &isolated.sensitive_values,
        cancelled,
    );

    // Stop and reap the isolated core before inspecting or promoting temp cache
    // files so every file handle is flushed and closed on all platforms.
    process.shutdown();
    ready_result?;

    promote_updated_http_cache_files(
        temp_dir.path(),
        working_dir,
        &referenced,
        &seeded_http_digests,
    )?;
    Ok(())
}

// -----------------------------------------------------------------------------
// Rule & provider extraction
// -----------------------------------------------------------------------------

#[derive(Clone, Debug, Eq, PartialEq)]
enum RuleProviderKind {
    Http {
        rel_path: Option<PathBuf>,
        proxy: Option<String>,
    },
    File {
        rel_path: PathBuf,
    },
    Inline,
}

#[derive(Clone, Debug)]
struct RuleProviderSpec {
    name: String,
    kind: RuleProviderKind,
    isolated_mapping: Mapping,
}

impl RuleProviderSpec {
    fn http_proxy(&self) -> Option<&str> {
        match &self.kind {
            RuleProviderKind::Http { proxy, .. } => proxy.as_deref(),
            RuleProviderKind::File { .. } | RuleProviderKind::Inline => None,
        }
    }

    fn is_http(&self) -> bool {
        matches!(self.kind, RuleProviderKind::Http { .. })
    }
}

fn extract_referenced_rule_providers(
    root: &Mapping,
    working_dir: &Path,
) -> Result<Vec<RuleProviderSpec>, AppError> {
    let referenced_names = collect_referenced_rule_provider_names(root);
    if referenced_names.is_empty() {
        return Ok(Vec::new());
    }

    let providers_map = root.get("rule-providers").and_then(Value::as_mapping);
    let mut seen_http_paths: HashMap<PathBuf, String> = HashMap::new();
    let mut seen_file_paths: HashMap<PathBuf, String> = HashMap::new();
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

        match provider_type.to_ascii_lowercase().as_str() {
            "http" => {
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

                let rel_path = match provider_map.get("path") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw_path)) if raw_path.trim().is_empty() => None,
                    Some(Value::String(raw_path)) => {
                        let normalized =
                            normalize_provider_rel_path(working_dir, raw_path, &name, "HTTP")?;
                        if let Some(existing_owner) =
                            seen_http_paths.insert(normalized.clone(), name.clone())
                        {
                            return Err(AppError::new(
                                ErrorCode::ValidationFailed,
                                format!(
                                    "HTTP rule-providers '{existing_owner}' and '{name}' target the same cache path '{}'",
                                    slash_path(&normalized)
                                ),
                            ));
                        }
                        if let Some(file_owner) = seen_file_paths.get(&normalized) {
                            return Err(AppError::new(
                                ErrorCode::ValidationFailed,
                                format!(
                                    "HTTP rule-provider '{name}' cache path '{}' conflicts with file rule-provider '{file_owner}'",
                                    slash_path(&normalized)
                                ),
                            ));
                        }
                        Some(normalized)
                    }
                    Some(_) => {
                        return Err(AppError::new(
                            ErrorCode::ValidationFailed,
                            format!("HTTP rule-provider '{name}' has non-string 'path'"),
                        ));
                    }
                };

                let proxy = match provider_map.get("proxy") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw)) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            None
                        } else if trimmed.chars().any(char::is_control) {
                            return Err(AppError::new(
                                ErrorCode::ValidationFailed,
                                format!(
                                    "HTTP rule-provider '{name}' has control characters in 'proxy'"
                                ),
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
                if let Some(rel) = &rel_path {
                    isolated_mapping.insert(
                        yaml_key("path"),
                        Value::String(format!("./{}", slash_path(rel))),
                    );
                } else {
                    isolated_mapping.remove("path");
                }
                if let Some(proxy_name) = &proxy {
                    isolated_mapping.insert(yaml_key("proxy"), Value::String(proxy_name.clone()));
                } else {
                    isolated_mapping.remove("proxy");
                }
                // Strip inline fallback payload so readiness reflects the actual
                // HTTP cache/remote fetch rather than masking a failed fetch.
                isolated_mapping.remove("payload");
                // Disable periodic background refresh during the short-lived
                // readiness check so a valid local cache is not immediately
                // forced to hit the network just because its mtime is older
                // than `interval`.
                isolated_mapping.remove("interval");

                specs.push(RuleProviderSpec {
                    name,
                    kind: RuleProviderKind::Http { rel_path, proxy },
                    isolated_mapping,
                });
            }
            "file" => {
                let raw_path = provider_map
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AppError::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "file rule-provider '{name}' must specify a 'path' under the Mihomo working directory"
                            ),
                        )
                    })?;
                let rel_path = normalize_provider_rel_path(working_dir, raw_path, &name, "file")?;
                if let Some(http_owner) = seen_http_paths.get(&rel_path) {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "file rule-provider '{name}' path '{}' conflicts with HTTP rule-provider '{http_owner}'",
                            slash_path(&rel_path)
                        ),
                    ));
                }
                seen_file_paths
                    .entry(rel_path.clone())
                    .or_insert_with(|| name.clone());

                let mut isolated_mapping = provider_map.clone();
                isolated_mapping.insert(
                    yaml_key("path"),
                    Value::String(format!("./{}", slash_path(&rel_path))),
                );
                // Strip inline fallback payload so an empty or corrupt file is
                // reported honestly instead of silently falling back.
                isolated_mapping.remove("payload");
                isolated_mapping.remove("interval");

                specs.push(RuleProviderSpec {
                    name,
                    kind: RuleProviderKind::File { rel_path },
                    isolated_mapping,
                });
            }
            "inline" => {
                let isolated_mapping = provider_map.clone();
                specs.push(RuleProviderSpec {
                    name,
                    kind: RuleProviderKind::Inline,
                    isolated_mapping,
                });
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("rule-provider '{name}' has unsupported type '{other}'"),
                ));
            }
        }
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
// Path normalization & staging into isolated temp working_dir
// -----------------------------------------------------------------------------

fn normalize_provider_rel_path(
    working_dir: &Path,
    raw_path: &str,
    provider_name: &str,
    provider_label: &str,
) -> Result<PathBuf, AppError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "{provider_label} rule-provider '{provider_name}' has an empty or invalid 'path'"
            ),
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
                        "{provider_label} rule-provider '{provider_name}' path must stay inside the Mihomo working directory"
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
                        format!(
                            "{provider_label} rule-provider '{provider_name}' has an invalid path segment"
                        ),
                    ));
                }
                normalized.push(segment);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "{provider_label} rule-provider '{provider_name}' path must not escape the Mihomo working directory"
                    ),
                ));
            }
        }
    }

    if normalized.as_os_str().is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "{provider_label} rule-provider '{provider_name}' path cannot point to the working directory root"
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
                "{provider_label} rule-provider '{provider_name}' path cannot target protected Mihomo runtime files"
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

/// Stages existing production files for referenced `http` (optional cache) and
/// `file` (required source) providers into `temp_dir`, returning SHA-256 digests
/// of seeded HTTP caches so unchanged valid caches are never unnecessarily
/// re-promoted into production.
fn stage_existing_provider_files(
    working_dir: &Path,
    temp_dir: &Path,
    specs: &[RuleProviderSpec],
) -> Result<HashMap<PathBuf, [u8; 32]>, AppError> {
    let mut seeded_http_digests = HashMap::new();
    let mut staged_paths: HashMap<PathBuf, [u8; 32]> = HashMap::new();

    for spec in specs {
        match &spec.kind {
            RuleProviderKind::Http {
                rel_path: Some(rel_path),
                ..
            } => {
                prepare_temp_provider_parent(temp_dir, rel_path)?;
                if let Some(src) = existing_safe_production_file(working_dir, rel_path)? {
                    let digest = copy_private_with_sha256(&src, &temp_dir.join(rel_path))
                        .map_err(storage_io_error)?;
                    seeded_http_digests.insert(rel_path.clone(), digest);
                    staged_paths.insert(rel_path.clone(), digest);
                }
            }
            RuleProviderKind::Http { rel_path: None, .. } => {}
            RuleProviderKind::File { rel_path } => {
                prepare_temp_provider_parent(temp_dir, rel_path)?;
                let Some(src) = existing_safe_production_file(working_dir, rel_path)? else {
                    return Err(AppError::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "file rule-provider '{}' source file '{}' does not exist",
                            spec.name,
                            slash_path(rel_path)
                        ),
                    ));
                };
                if !staged_paths.contains_key(rel_path) {
                    let digest = copy_private_with_sha256(&src, &temp_dir.join(rel_path))
                        .map_err(storage_io_error)?;
                    staged_paths.insert(rel_path.clone(), digest);
                }
            }
            RuleProviderKind::Inline => {}
        }
    }

    // Check if any referenced HTTP provider uses Mihomo's default hashed path
    // (`rules/<md5(url)>` when `path` is omitted). If so, seed existing files
    // under `working_dir/rules/` and promote any new/changed files after Mihomo
    // verifies them.
    let has_unpathed_http = specs
        .iter()
        .any(|spec| matches!(spec.kind, RuleProviderKind::Http { rel_path: None, .. }));
    if has_unpathed_http {
        let prod_rules_dir = working_dir.join(HASHED_RULES_DIR);
        if let Ok(meta) = fs::symlink_metadata(&prod_rules_dir) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "rule-provider default cache directory 'rules' must be a real directory",
                ));
            }
            let temp_rules_dir = temp_dir.join(HASHED_RULES_DIR);
            if !temp_rules_dir.exists() {
                create_private_dir_exact(&temp_rules_dir).map_err(storage_io_error)?;
            }
            for entry in fs::read_dir(&prod_rules_dir).map_err(storage_io_error)? {
                let entry = entry.map_err(storage_io_error)?;
                let file_type = entry.file_type().map_err(storage_io_error)?;
                if file_type.is_symlink() || !file_type.is_file() {
                    continue;
                }
                let rel_path = PathBuf::from(HASHED_RULES_DIR).join(entry.file_name());
                if staged_paths.contains_key(&rel_path) {
                    continue;
                }
                let digest = copy_private_with_sha256(&entry.path(), &temp_dir.join(&rel_path))
                    .map_err(storage_io_error)?;
                seeded_http_digests.insert(rel_path.clone(), digest);
                staged_paths.insert(rel_path, digest);
            }
        }
    }

    Ok(seeded_http_digests)
}

fn existing_safe_production_file(
    working_dir: &Path,
    rel_path: &Path,
) -> Result<Option<PathBuf>, AppError> {
    match fs::symlink_metadata(working_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "Mihomo working directory must be a real directory, not a symlink or file",
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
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
                                "rule-provider parent '{}' must be a real directory",
                                slash_path(parent)
                            ),
                        ));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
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
                        "rule-provider path '{}' must be a regular file, not a symlink or directory",
                        slash_path(rel_path)
                    ),
                ));
            }
            Ok(Some(dest))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(storage_io_error(error)),
    }
}

fn copy_private_with_sha256(src: &Path, dst: &Path) -> io::Result<[u8; 32]> {
    let mut reader = fs::File::open(src)?;
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut writer = options.open(dst)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

fn file_sha256(path: &Path) -> io::Result<[u8; 32]> {
    let mut reader = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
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
    specs: &[RuleProviderSpec],
    controller_addr: SocketAddr,
    secret: &str,
) -> Result<IsolatedReadinessConfig, AppError> {
    let (copied_proxies, copied_groups) = collect_required_static_outlets(root, specs)?;

    let mut sensitive_values = Vec::new();
    for proxy in &copied_proxies {
        collect_sensitive_yaml_values(proxy, &mut sensitive_values);
    }

    let mut providers_map = Mapping::new();
    let mut rules = Vec::with_capacity(specs.len() + 1);
    for spec in specs {
        if spec.is_http() {
            collect_sensitive_provider_headers(&spec.isolated_mapping, &mut sensitive_values);
        }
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
    specs: &[RuleProviderSpec],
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

    for spec in specs {
        let Some(proxy_name) = spec.http_proxy() else {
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
// Isolated core process & native controller verification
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

#[allow(clippy::too_many_arguments)]
fn poll_providers_until_ready(
    process: &mut IsolatedCoreProcess,
    controller_addr: SocketAddr,
    secret: &str,
    specs: &[RuleProviderSpec],
    seeded_http_digests: &HashMap<PathBuf, [u8; 32]>,
    timeout: Duration,
    sensitive_values: &[String],
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<(), AppError> {
    let deadline = Instant::now() + timeout;
    let mut last_pending: Option<String> = None;

    loop {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(AppError::new(ErrorCode::Conflict, "Rule check cancelled"));
        }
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
                    "rule-provider readiness timed out after {}ms ({summary})",
                    timeout.as_millis()
                )
            } else {
                format!(
                    "rule-provider readiness timed out after {}ms ({summary}): {detail}",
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
                match evaluate_providers_response(&response.body, specs, seeded_http_digests) {
                    ProvidersCheckState::AllReady => return Ok(()),
                    ProvidersCheckState::PermanentFailure(reason) => {
                        process.shutdown();
                        let detail = process.collect_redacted_output(secret, sensitive_values);
                        let message = if detail.is_empty() {
                            format!("rule-provider readiness failed: {reason}")
                        } else {
                            format!("rule-provider readiness failed: {reason} ({detail})")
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

/// Evaluates `GET /providers/rules` purely from Mihomo's native controller
/// payload without touching disk files during polling.
fn evaluate_providers_response(
    body: &str,
    specs: &[RuleProviderSpec],
    seeded_http_digests: &HashMap<PathBuf, [u8; 32]>,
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

    for spec in specs {
        let Some(entry) = providers.get(&spec.name) else {
            pending_reasons.push(format!("'{}' missing from /providers/rules", spec.name));
            continue;
        };

        let rule_count = entry
            .get("ruleCount")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if rule_count > 0 {
            continue;
        }

        let updated_at = entry
            .get("updatedAt")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or("");

        match &spec.kind {
            // Inline providers are parsed synchronously during config parse;
            // `ruleCount == 0` is always a permanent failure (e.g. invalid
            // classical rule such as `BOGUS,x` or empty payload).
            RuleProviderKind::Inline => {
                permanent_empty.push(format!("inline provider '{}' loaded 0 rules", spec.name));
            }
            // File providers have no remote fallback: a non-zero `updatedAt`
            // with `ruleCount == 0` means Mihomo read the file and loaded zero
            // valid rules (e.g. empty file, invalid rules, or broken MRS).
            RuleProviderKind::File { .. } => {
                if has_nonzero_updated_at(updated_at) {
                    permanent_empty.push(format!("file provider '{}' loaded 0 rules", spec.name));
                } else {
                    pending_reasons.push(format!("'{}' has ruleCount=0", spec.name));
                }
            }
            // For HTTP providers:
            // - If a pre-existing local cache was staged into temp_dir, Mihomo
            //   sets `updatedAt = stat.ModTime()` BEFORE falling back to remote
            //   HTTP fetch when local parsing fails (see mihomo `Fetcher.Initial()`).
            //   Keep polling until remote fallback populates `ruleCount > 0` or
            //   the bounded timeout expires.
            // - If no local cache was staged, a non-zero `updatedAt` with
            //   `ruleCount == 0` means the remote download succeeded and parsed
            //   with zero valid rules -> fail fast without waiting for timeout.
            RuleProviderKind::Http { rel_path, .. } => {
                let was_seeded = match rel_path {
                    Some(p) => seeded_http_digests.contains_key(p),
                    None => seeded_http_digests
                        .keys()
                        .any(|p| p.starts_with(HASHED_RULES_DIR)),
                };
                if !was_seeded && has_nonzero_updated_at(updated_at) {
                    permanent_empty.push(format!("HTTP provider '{}' loaded 0 rules", spec.name));
                } else {
                    pending_reasons.push(format!("'{}' has ruleCount=0", spec.name));
                }
            }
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
// One-shot post-verification validation & atomic HTTP cache promotion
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

/// Validates every HTTP provider's cached artifact once after Mihomo exits and
/// atomically promotes only missing or updated HTTP cache files into production
/// `working_dir`. Already-ready HTTP caches (unchanged SHA-256) and `file` /
/// `inline` providers are left untouched.
fn promote_updated_http_cache_files(
    temp_working_dir: &Path,
    working_dir: &Path,
    specs: &[RuleProviderSpec],
    seeded_http_digests: &HashMap<PathBuf, [u8; 32]>,
) -> Result<(), AppError> {
    let mut to_promote: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut handled_paths: HashSet<PathBuf> = HashSet::new();

    for spec in specs {
        let RuleProviderKind::Http {
            rel_path: Some(rel_path),
            ..
        } = &spec.kind
        else {
            continue;
        };

        let src = temp_working_dir.join(rel_path);
        let meta = fs::symlink_metadata(&src).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "HTTP rule-provider '{}' did not produce a cache file at '{}'",
                    spec.name,
                    slash_path(rel_path)
                ),
            )
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "HTTP rule-provider '{}' produced an empty or non-regular cache file at '{}'",
                    spec.name,
                    slash_path(rel_path)
                ),
            ));
        }

        handled_paths.insert(rel_path.clone());
        if let Some(seeded_digest) = seeded_http_digests.get(rel_path) {
            let current_digest = file_sha256(&src).map_err(storage_io_error)?;
            if &current_digest == seeded_digest {
                // Production cache was already valid and accepted as-is by
                // Mihomo; skip redundant copy/rename.
                continue;
            }
        }

        to_promote.push((rel_path.clone(), src));
    }

    // Exclude file provider paths from automatic promotion even if they happen
    // to live under `rules/` alongside an unpathed HTTP provider.
    for spec in specs {
        if let RuleProviderKind::File { rel_path } = &spec.kind {
            handled_paths.insert(rel_path.clone());
        }
    }

    let has_unpathed_http = specs
        .iter()
        .any(|spec| matches!(spec.kind, RuleProviderKind::Http { rel_path: None, .. }));
    if has_unpathed_http {
        let temp_rules_dir = temp_working_dir.join(HASHED_RULES_DIR);
        if let Ok(meta) = fs::symlink_metadata(&temp_rules_dir)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            for entry in fs::read_dir(&temp_rules_dir).map_err(storage_io_error)? {
                let entry = entry.map_err(storage_io_error)?;
                let file_type = entry.file_type().map_err(storage_io_error)?;
                if file_type.is_symlink() || !file_type.is_file() {
                    continue;
                }
                let src = entry.path();
                if fs::symlink_metadata(&src).map_err(storage_io_error)?.len() == 0 {
                    continue;
                }
                let rel_path = PathBuf::from(HASHED_RULES_DIR).join(entry.file_name());
                if handled_paths.contains(&rel_path) {
                    continue;
                }
                if let Some(seeded_digest) = seeded_http_digests.get(&rel_path) {
                    let current_digest = file_sha256(&src).map_err(storage_io_error)?;
                    if &current_digest == seeded_digest {
                        continue;
                    }
                }
                to_promote.push((rel_path, src));
            }
        }
    }

    if to_promote.is_empty() {
        return Ok(());
    }

    ensure_safe_working_dir(working_dir)?;
    let mut staged = StagedPromotions::new(to_promote.len());
    for (rel_path, src) in to_promote {
        ensure_safe_production_dest(working_dir, &rel_path)?;
        let dest = working_dir.join(&rel_path);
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
    fn skips_when_no_rule_providers_are_referenced() {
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
  unused_file:
    type: file
    behavior: domain
    path: ./rulesets/missing.yaml
  unused_inline:
    type: inline
    behavior: classical
    payload:
      - "BOGUS,x"
rules:
  - DOMAIN-SUFFIX,example.com,DIRECT
  - MATCH,DIRECT
"#;
        ensure_ready(&missing_binary, &dir.0, yaml).unwrap();
    }

    #[test]
    fn extracts_referenced_http_file_and_inline_providers_across_logical_and_sub_rules() {
        let dir = TestDir::new("extract-all-kinds");
        let yaml = r#"
mode: rule
rule-providers:
  cn_domain:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/cn.mrs
    path: ./rulesets/cn.mrs
    interval: 86400
    payload:
      - "+.fallback.example"
  ai_yaml:
    type: http
    behavior: domain
    format: yaml
    url: https://example.com/ai.yaml
  local_file:
    type: file
    behavior: domain
    format: yaml
    path: ./rulesets/local.yaml
    payload:
      - "+.fallback-file.example"
  inline_classical:
    type: inline
    behavior: classical
    payload:
      - "BOGUS,x"
  unused_http:
    type: http
    behavior: domain
    url: https://example.com/unused.yaml
    path: ./rulesets/unused.yaml
sub-rules:
  nested_sub:
    - RULE-SET,local_file,REJECT
    - RULE-SET,inline_classical,DIRECT
rules:
  - AND,((RULE-SET,cn_domain),(NOT,((RULE-SET,ai_yaml)))),DIRECT
  - SUB-RULE,(NETWORK,tcp),nested_sub
  - MATCH,DIRECT
"#;
        let root: Value = serde_yaml::from_str(yaml).unwrap();
        let specs = extract_referenced_rule_providers(root.as_mapping().unwrap(), &dir.0).unwrap();
        let by_name: HashMap<&str, &RuleProviderSpec> =
            specs.iter().map(|s| (s.name.as_str(), s)).collect();

        assert_eq!(by_name.len(), 4);
        assert!(!by_name.contains_key("unused_http"));

        let cn = by_name["cn_domain"];
        assert_eq!(
            cn.kind,
            RuleProviderKind::Http {
                rel_path: Some(PathBuf::from("rulesets/cn.mrs")),
                proxy: None,
            }
        );
        assert!(cn.isolated_mapping.get("payload").is_none());
        assert!(cn.isolated_mapping.get("interval").is_none());

        let ai = by_name["ai_yaml"];
        assert_eq!(
            ai.kind,
            RuleProviderKind::Http {
                rel_path: None,
                proxy: None,
            }
        );
        assert!(ai.isolated_mapping.get("path").is_none());

        let local = by_name["local_file"];
        assert_eq!(
            local.kind,
            RuleProviderKind::File {
                rel_path: PathBuf::from("rulesets/local.yaml"),
            }
        );
        assert!(local.isolated_mapping.get("payload").is_none());
        assert!(local.isolated_mapping.get("interval").is_none());

        let inline = by_name["inline_classical"];
        assert_eq!(inline.kind, RuleProviderKind::Inline);
        assert_eq!(
            inline.isolated_mapping["payload"][0].as_str(),
            Some("BOGUS,x")
        );
    }

    #[test]
    fn stages_existing_http_and_file_sources_and_fails_on_missing_file_provider() {
        let prod_dir = TestDir::new("stage-prod");
        let temp_dir = TestDir::new("stage-temp");
        fs::create_dir_all(prod_dir.0.join("rulesets")).unwrap();
        // Truncated MRS with valid Zstd magic must still be staged so Mihomo
        // itself parses/rejects/re-fetches it rather than trusting magic bytes.
        let truncated_mrs = valid_mrs_bytes();
        fs::write(prod_dir.0.join("rulesets/cn.mrs"), &truncated_mrs).unwrap();
        // Native Mihomo YAML `rules:` key (not only `payload:`) must be staged
        // without custom YAML key assumptions.
        let yaml_rules = b"rules:\n  - '+.example.com'\n";
        fs::write(prod_dir.0.join("rulesets/local.yaml"), yaml_rules).unwrap();

        let specs = vec![
            RuleProviderSpec {
                name: "cn_domain".to_owned(),
                kind: RuleProviderKind::Http {
                    rel_path: Some(PathBuf::from("rulesets/cn.mrs")),
                    proxy: None,
                },
                isolated_mapping: Mapping::new(),
            },
            RuleProviderSpec {
                name: "local_rules".to_owned(),
                kind: RuleProviderKind::File {
                    rel_path: PathBuf::from("rulesets/local.yaml"),
                },
                isolated_mapping: Mapping::new(),
            },
            RuleProviderSpec {
                name: "inline_set".to_owned(),
                kind: RuleProviderKind::Inline,
                isolated_mapping: Mapping::new(),
            },
        ];

        let seeded = stage_existing_provider_files(&prod_dir.0, &temp_dir.0, &specs).unwrap();
        assert_eq!(seeded.len(), 1);
        assert_eq!(
            fs::read(temp_dir.0.join("rulesets/cn.mrs")).unwrap(),
            truncated_mrs
        );
        assert_eq!(
            fs::read(temp_dir.0.join("rulesets/local.yaml")).unwrap(),
            yaml_rules
        );

        let missing_file_spec = vec![RuleProviderSpec {
            name: "missing_local".to_owned(),
            kind: RuleProviderKind::File {
                rel_path: PathBuf::from("rulesets/does-not-exist.yaml"),
            },
            isolated_mapping: Mapping::new(),
        }];
        let err = stage_existing_provider_files(&prod_dir.0, &temp_dir.0, &missing_file_spec)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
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
  local_file:
    type: file
    behavior: domain
    format: yaml
    path: ./rulesets/local.yaml
  inline_bad:
    type: inline
    behavior: classical
    payload:
      - "BOGUS,x"
  unused_http:
    type: http
    behavior: domain
    format: mrs
    url: https://example.com/unused.mrs
    path: ./rulesets/unused.mrs
rules:
  - RULE-SET,cn_domain,DIRECT
  - RULE-SET,local_file,DIRECT
  - RULE-SET,inline_bad,DIRECT
  - MATCH,Proxy
"#;
        let root: Value = serde_yaml::from_str(yaml).unwrap();
        let root_map = root.as_mapping().unwrap();
        let specs = extract_referenced_rule_providers(root_map, &dir.0).unwrap();
        assert_eq!(specs.len(), 3);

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

        // Referenced HTTP, file, and inline providers are all present
        assert_eq!(parsed["rule-providers"]["cn_domain"]["proxy"], "Proxy");
        assert_eq!(
            parsed["rule-providers"]["cn_domain"]["path"],
            "./rulesets/cn.mrs"
        );
        assert_eq!(
            parsed["rule-providers"]["local_file"]["path"],
            "./rulesets/local.yaml"
        );
        assert_eq!(
            parsed["rule-providers"]["inline_bad"]["payload"][0],
            "BOGUS,x"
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
    fn rejects_path_traversal_protected_files_and_duplicate_http_paths() {
        let dir = TestDir::new("bad-paths");
        for bad_path in [
            "../escape.mrs",
            "/etc/passwd",
            "cache.db",
            "config.yaml",
            ".",
        ] {
            let err = normalize_provider_rel_path(&dir.0, bad_path, "p", "HTTP").unwrap_err();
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
            extract_referenced_rule_providers(root.as_mapping().unwrap(), &dir.0).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);

        let conflict_yaml = r#"
rule-providers:
  http_a:
    type: http
    behavior: domain
    format: yaml
    url: https://example.com/a.yaml
    path: ./rulesets/shared.yaml
  file_b:
    type: file
    behavior: domain
    format: yaml
    path: rulesets/shared.yaml
rules:
  - RULE-SET,http_a,DIRECT
  - RULE-SET,file_b,DIRECT
"#;
        let conflict_root: Value = serde_yaml::from_str(conflict_yaml).unwrap();
        let conflict_err =
            extract_referenced_rule_providers(conflict_root.as_mapping().unwrap(), &dir.0)
                .unwrap_err();
        assert_eq!(conflict_err.code, ErrorCode::ValidationFailed);
    }

    #[test]
    fn evaluates_controller_rule_count_for_http_file_and_inline_providers() {
        let http_spec = RuleProviderSpec {
            name: "cn_domain".to_owned(),
            kind: RuleProviderKind::Http {
                rel_path: Some(PathBuf::from("rulesets/cn.mrs")),
                proxy: None,
            },
            isolated_mapping: Mapping::new(),
        };
        let file_spec = RuleProviderSpec {
            name: "local_file".to_owned(),
            kind: RuleProviderKind::File {
                rel_path: PathBuf::from("rulesets/local.yaml"),
            },
            isolated_mapping: Mapping::new(),
        };
        let inline_spec = RuleProviderSpec {
            name: "inline_classical".to_owned(),
            kind: RuleProviderKind::Inline,
            isolated_mapping: Mapping::new(),
        };

        let empty_seeded: HashMap<PathBuf, [u8; 32]> = HashMap::new();
        let mut seeded_http = HashMap::new();
        seeded_http.insert(PathBuf::from("rulesets/cn.mrs"), [0u8; 32]);

        // Missing from /providers/rules -> Pending
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{}}"#,
                std::slice::from_ref(&http_spec),
                &empty_seeded
            ),
            ProvidersCheckState::Pending(_)
        ));

        // HTTP ruleCount=0 with zero updatedAt -> Pending
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":0,"updatedAt":"0001-01-01T00:00:00Z"}}}"#,
                std::slice::from_ref(&http_spec),
                &empty_seeded
            ),
            ProvidersCheckState::Pending(_)
        ));

        // Unseeded HTTP ruleCount=0 with non-zero updatedAt (remote returned empty/invalid rules) -> PermanentFailure
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":0,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                std::slice::from_ref(&http_spec),
                &empty_seeded
            ),
            ProvidersCheckState::PermanentFailure(_)
        ));

        // Seeded HTTP ruleCount=0 with non-zero updatedAt (corrupt/truncated local cache mtime set
        // before Mihomo finishes remote fallback) -> stays Pending so remote download can recover
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":0,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                std::slice::from_ref(&http_spec),
                &seeded_http
            ),
            ProvidersCheckState::Pending(_)
        ));

        // Empty file provider (ruleCount=0 with non-zero updatedAt) -> PermanentFailure
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"local_file":{"ruleCount":0,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                std::slice::from_ref(&file_spec),
                &empty_seeded
            ),
            ProvidersCheckState::PermanentFailure(_)
        ));

        // Invalid classical inline provider (e.g. BOGUS,x -> ruleCount=0) -> PermanentFailure
        assert!(matches!(
            evaluate_providers_response(
                r#"{"providers":{"inline_classical":{"ruleCount":0,"updatedAt":"0001-01-01T00:00:00Z"}}}"#,
                std::slice::from_ref(&inline_spec),
                &empty_seeded
            ),
            ProvidersCheckState::PermanentFailure(_)
        ));

        // All three report ruleCount > 0 (polling relies only on controller response) -> AllReady
        assert_eq!(
            evaluate_providers_response(
                r#"{"providers":{"cn_domain":{"ruleCount":12,"updatedAt":"2026-12-29T15:00:00Z"},"local_file":{"ruleCount":3,"updatedAt":"2026-12-29T15:00:00Z"},"inline_classical":{"ruleCount":1,"updatedAt":"2026-12-29T15:00:00Z"}}}"#,
                &[http_spec, file_spec, inline_spec],
                &seeded_http
            ),
            ProvidersCheckState::AllReady
        );
    }

    #[test]
    fn promotes_only_new_or_repaired_http_caches_without_touching_ready_caches_or_cache_db() {
        let prod_dir = TestDir::new("promote-prod");
        let temp_dir = TestDir::new("promote-temp");
        let prod_cache_db = prod_dir.0.join("cache.db");
        fs::write(&prod_cache_db, b"prod-cache-db-sentinel").unwrap();
        fs::create_dir_all(prod_dir.0.join("rulesets")).unwrap();
        fs::create_dir_all(temp_dir.0.join("rulesets")).unwrap();

        // Already-valid production cache: same bytes in temp_dir -> must not be rewritten.
        let ready_bytes = b"rules:\n  - '+.already-ready.example'\n";
        let ready_prod_path = prod_dir.0.join("rulesets/ready.yaml");
        fs::write(&ready_prod_path, ready_bytes).unwrap();

        // Truncated/corrupt production cache: Mihomo replaced it in temp_dir -> must be promoted.
        let corrupt_prod_path = prod_dir.0.join("rulesets/repaired.mrs");
        fs::write(&corrupt_prod_path, b"truncated").unwrap();

        // Local file provider: must never be promoted or modified.
        let file_prod_path = prod_dir.0.join("rulesets/local.yaml");
        fs::write(&file_prod_path, b"rules:\n  - '+.local.example'\n").unwrap();

        let specs = vec![
            RuleProviderSpec {
                name: "ready_http".to_owned(),
                kind: RuleProviderKind::Http {
                    rel_path: Some(PathBuf::from("rulesets/ready.yaml")),
                    proxy: None,
                },
                isolated_mapping: Mapping::new(),
            },
            RuleProviderSpec {
                name: "repaired_http".to_owned(),
                kind: RuleProviderKind::Http {
                    rel_path: Some(PathBuf::from("rulesets/repaired.mrs")),
                    proxy: None,
                },
                isolated_mapping: Mapping::new(),
            },
            RuleProviderSpec {
                name: "fresh_http".to_owned(),
                kind: RuleProviderKind::Http {
                    rel_path: Some(PathBuf::from("rulesets/fresh.mrs")),
                    proxy: None,
                },
                isolated_mapping: Mapping::new(),
            },
            RuleProviderSpec {
                name: "local_file".to_owned(),
                kind: RuleProviderKind::File {
                    rel_path: PathBuf::from("rulesets/local.yaml"),
                },
                isolated_mapping: Mapping::new(),
            },
        ];

        let seeded = stage_existing_provider_files(&prod_dir.0, &temp_dir.0, &specs).unwrap();
        assert_eq!(seeded.len(), 2);

        // Simulate Mihomo repairing `repaired.mrs` and downloading `fresh.mrs`,
        // while keeping `ready.yaml` untouched.
        let repaired_bytes = b"repaired-valid-mrs-payload";
        let fresh_bytes = valid_mrs_bytes();
        fs::write(temp_dir.0.join("rulesets/repaired.mrs"), repaired_bytes).unwrap();
        fs::write(temp_dir.0.join("rulesets/fresh.mrs"), &fresh_bytes).unwrap();

        #[cfg(unix)]
        let ready_ino_before = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&ready_prod_path).unwrap().ino()
        };

        promote_updated_http_cache_files(&temp_dir.0, &prod_dir.0, &specs, &seeded).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            // Unchanged valid cache kept its original inode (not replaced).
            assert_eq!(
                fs::metadata(&ready_prod_path).unwrap().ino(),
                ready_ino_before
            );
            let mode = fs::metadata(prod_dir.0.join("rulesets/fresh.mrs"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert_eq!(fs::read(&ready_prod_path).unwrap(), ready_bytes);
        assert_eq!(fs::read(&corrupt_prod_path).unwrap(), repaired_bytes);
        assert_eq!(
            fs::read(prod_dir.0.join("rulesets/fresh.mrs")).unwrap(),
            fresh_bytes
        );
        assert_eq!(
            fs::read(&file_prod_path).unwrap(),
            b"rules:\n  - '+.local.example'\n"
        );
        assert_eq!(fs::read(&prod_cache_db).unwrap(), b"prod-cache-db-sentinel");

        // No leftover .tmp files in production rulesets/
        let entries: Vec<_> = fs::read_dir(prod_dir.0.join("rulesets"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!entries.iter().any(|name| name.ends_with(".tmp")));
    }

    #[test]
    fn poll_verifies_bearer_secret_over_loopback_controller_without_disk_parsing() {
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

        let specs = vec![RuleProviderSpec {
            name: "cn_domain".to_owned(),
            kind: RuleProviderKind::Http {
                rel_path: Some(PathBuf::from("rulesets/cn.mrs")),
                proxy: None,
            },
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
            &HashMap::new(),
            Duration::from_secs(2),
            &[],
            &std::sync::atomic::AtomicBool::new(false),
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

        let specs = vec![RuleProviderSpec {
            name: "cn_domain".to_owned(),
            kind: RuleProviderKind::Http {
                rel_path: Some(PathBuf::from("rulesets/cn.mrs")),
                proxy: None,
            },
            isolated_mapping: Mapping::new(),
        }];
        let err =
            promote_updated_http_cache_files(&temp_dir.0, &prod_dir.0, &specs, &HashMap::new())
                .unwrap_err();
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
