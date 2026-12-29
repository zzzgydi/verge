use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};

use crate::{
    config::pipeline::compile::split_rule_tokens,
    domain::{
        AppError, ComposedRoute, ComposedRouting, ErrorCode, RuleSet, is_builtin_rule_target,
        validate_rule_target,
    },
};

use super::{DataPaths, atomic_write_private, read_bounded, storage_error};

pub const PRIVATE_RULESET_ID: &str = "private";
const RULESETS_FILENAME: &str = "rulesets.json";
const RULESETS_SUBDIR: &str = "rulesets";
const RULESETS_STORE_VERSION: u32 = 1;
const RULESETS_FILE_LIMIT: usize = 4 * 1024 * 1024;
const MAX_RULESET_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_RULESET_ID_LEN: usize = 64;
const MAX_RULESET_NAME_LEN: usize = 128;
const MAX_RULESET_CATEGORY_LEN: usize = 64;
const MAX_RULESET_URL_LEN: usize = 2048;
const MAX_INLINE_PAYLOAD_ENTRIES: usize = 20_000;
const DEFAULT_HTTP_INTERVAL: u64 = 86_400;
const DEFAULT_PRIMARY_GROUP: &str = "Proxy";

const BUILTIN_CATALOG_JSON: &str = include_str!("../../../../assets/rulesets/catalog.json");

#[derive(Debug, Deserialize)]
struct CatalogRuleSetEntry {
    id: String,
    name: String,
    #[serde(default)]
    category: String,
    source: String,
    behavior: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    payload: Vec<String>,
    #[serde(default)]
    interval: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredRuleSets {
    #[serde(default = "default_store_version")]
    version: u32,
    #[serde(default)]
    rulesets: Vec<RuleSet>,
}

const fn default_store_version() -> u32 {
    RULESETS_STORE_VERSION
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StoredRuleSetsFile {
    Wrapped(StoredRuleSets),
    List(Vec<RuleSet>),
}

fn rulesets_file(paths: &DataPaths) -> PathBuf {
    paths.config_dir().join(RULESETS_FILENAME)
}

fn mihomo_rulesets_dir(paths: &DataPaths) -> PathBuf {
    paths.mihomo_work_dir().join(RULESETS_SUBDIR)
}

fn yaml_key(key: &str) -> Value {
    Value::String(key.to_owned())
}

fn map_get_str<'a>(map: &'a Mapping, key: &str) -> Option<&'a str> {
    map.get(yaml_key(key)).and_then(Value::as_str)
}

fn trim_optional(value: Option<String>) -> Option<String> {
    value
        .map(|raw| raw.trim().to_owned())
        .filter(|trimmed| !trimmed.is_empty())
}

fn default_private_payload() -> Vec<String> {
    vec![
        "DOMAIN,localhost".to_owned(),
        "DOMAIN-SUFFIX,local".to_owned(),
        "DOMAIN-SUFFIX,localhost".to_owned(),
        "DOMAIN-SUFFIX,lan".to_owned(),
        "IP-CIDR,127.0.0.0/8,no-resolve".to_owned(),
        "IP-CIDR,10.0.0.0/8,no-resolve".to_owned(),
        "IP-CIDR,172.16.0.0/12,no-resolve".to_owned(),
        "IP-CIDR,192.168.0.0/16,no-resolve".to_owned(),
        "IP-CIDR,169.254.0.0/16,no-resolve".to_owned(),
        "IP-CIDR,100.64.0.0/10,no-resolve".to_owned(),
        "IP-CIDR6,::1/128,no-resolve".to_owned(),
        "IP-CIDR6,fc00::/7,no-resolve".to_owned(),
        "IP-CIDR6,fe80::/10,no-resolve".to_owned(),
    ]
}

fn default_private_ruleset() -> RuleSet {
    RuleSet {
        id: PRIVATE_RULESET_ID.to_owned(),
        name: "Private / LAN".to_owned(),
        category: "builtin".to_owned(),
        source: "inline".to_owned(),
        behavior: "classical".to_owned(),
        format: "yaml".to_owned(),
        url: None,
        path: None,
        payload: default_private_payload(),
        interval: None,
        builtin: true,
    }
}

fn validate_ruleset_id(raw: &str) -> Result<String, AppError> {
    let id = raw.trim();
    let valid = !id.is_empty()
        && id.len() <= MAX_RULESET_ID_LEN
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if !valid {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("ruleset id must be 1..={MAX_RULESET_ID_LEN} ASCII characters ([A-Za-z0-9_-])"),
        ));
    }
    Ok(id.to_owned())
}

fn validate_ruleset_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty()
        || name.chars().count() > MAX_RULESET_NAME_LEN
        || name.chars().any(|ch| ch.is_control())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("ruleset name must be 1..={MAX_RULESET_NAME_LEN} non-control characters"),
        ));
    }
    Ok(name.to_owned())
}

fn validate_ruleset_category(raw: &str) -> Result<String, AppError> {
    let category = raw.trim();
    if category.chars().count() > MAX_RULESET_CATEGORY_LEN
        || category.chars().any(|ch| ch.is_control())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "ruleset category must be at most {MAX_RULESET_CATEGORY_LEN} non-control characters"
            ),
        ));
    }
    Ok(category.to_owned())
}

fn validate_http_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_RULESET_URL_LEN
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "HTTP ruleset url must be a valid single-line HTTP/HTTPS URL",
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        AppError::new(
            ErrorCode::InvalidInput,
            "HTTP ruleset url is not a valid URL",
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "HTTP ruleset url must use http:// or https:// with a host",
        ));
    }
    Ok(trimmed.to_owned())
}

fn format_extension(format: &str) -> &'static str {
    match format {
        "mrs" => "mrs",
        "text" => "txt",
        _ => "yaml",
    }
}

fn is_managed_ruleset_path(raw: &str) -> bool {
    if raw.is_empty() || raw.contains('\\') || raw.chars().any(|ch| ch.is_control()) {
        return false;
    }
    let mut components = Path::new(raw).components();
    let Some(Component::Normal(dir)) = components.next() else {
        return false;
    };
    if dir != RULESETS_SUBDIR {
        return false;
    }
    let Some(Component::Normal(file)) = components.next() else {
        return false;
    };
    if components.next().is_some() {
        return false;
    }
    let Some(file_str) = file.to_str() else {
        return false;
    };
    !file_str.is_empty()
        && file_str != "."
        && file_str != ".."
        && file_str
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn validate_managed_ruleset_path(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if !is_managed_ruleset_path(trimmed) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "file ruleset path must be a managed path under 'rulesets/'",
        ));
    }
    Ok(trimmed.to_owned())
}

fn http_cache_path(id: &str, behavior: &str, format: &str, url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"http\0");
    hasher.update(id.as_bytes());
    hasher.update(b"\0");
    hasher.update(behavior.as_bytes());
    hasher.update(b"\0");
    hasher.update(format.as_bytes());
    hasher.update(b"\0");
    hasher.update(url.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!(
        "{RULESETS_SUBDIR}/{id}-{}.{}",
        &digest[..16],
        format_extension(format)
    )
}

fn file_cache_path(id: &str, behavior: &str, format: &str, bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"file\0");
    hasher.update(id.as_bytes());
    hasher.update(b"\0");
    hasher.update(behavior.as_bytes());
    hasher.update(b"\0");
    hasher.update(format.as_bytes());
    hasher.update(b"\0");
    hasher.update(bytes);
    let digest = hex::encode(hasher.finalize());
    format!(
        "{RULESETS_SUBDIR}/{id}-{}.{}",
        &digest[..16],
        format_extension(format)
    )
}

fn validate_inline_payload(
    behavior: &str,
    raw_payload: Vec<String>,
) -> Result<Vec<String>, AppError> {
    let mut cleaned = Vec::with_capacity(raw_payload.len());
    for entry in raw_payload {
        let line = entry.trim();
        if line.is_empty() {
            continue;
        }
        if line.chars().any(|ch| ch.is_control()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "inline ruleset payload entries must not contain control characters",
            ));
        }
        match behavior {
            "domain" => {
                if line.contains(',') || line.chars().any(|ch| ch.is_whitespace()) {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("invalid domain payload entry '{line}'"),
                    ));
                }
            }
            "ipcidr" => {
                line.parse::<ipnet::IpNet>().map_err(|_| {
                    AppError::new(
                        ErrorCode::InvalidInput,
                        format!("invalid ipcidr payload entry '{line}'"),
                    )
                })?;
            }
            "classical" => {
                let tokens = split_rule_tokens(line);
                if tokens.len() < 2 {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "invalid classical payload entry '{line}'; expected '<TYPE>,<PATTERN>[,no-resolve]'"
                        ),
                    ));
                }
                let kind = tokens[0].trim();
                let pattern = tokens[1].trim();
                if kind.is_empty()
                    || pattern.is_empty()
                    || kind.eq_ignore_ascii_case("MATCH")
                    || kind.eq_ignore_ascii_case("FINAL")
                {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("invalid classical payload entry '{line}'"),
                    ));
                }
            }
            _ => unreachable!("behavior already validated"),
        }
        cleaned.push(line.to_owned());
    }

    if cleaned.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "inline ruleset requires at least one non-empty payload entry",
        ));
    }
    if cleaned.len() > MAX_INLINE_PAYLOAD_ENTRIES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "inline ruleset payload exceeds maximum of {MAX_INLINE_PAYLOAD_ENTRIES} entries"
            ),
        ));
    }
    Ok(cleaned)
}

fn normalize_and_validate_ruleset(
    rule: RuleSet,
    builtin: bool,
    allow_external_file_path: bool,
) -> Result<RuleSet, AppError> {
    let id = validate_ruleset_id(&rule.id)?;
    let name = validate_ruleset_name(&rule.name)?;
    let category = validate_ruleset_category(&rule.category)?;
    let source = rule.source.trim().to_ascii_lowercase();
    if !matches!(source.as_str(), "http" | "file" | "inline") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported ruleset source '{}' for '{id}'; expected 'http', 'file', or 'inline'",
                rule.source
            ),
        ));
    }

    let behavior = rule.behavior.trim().to_ascii_lowercase();
    if !matches!(behavior.as_str(), "domain" | "ipcidr" | "classical") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported ruleset behavior '{}' for '{id}'; expected 'domain', 'ipcidr', or 'classical'",
                rule.behavior
            ),
        ));
    }

    let raw_format = rule.format.trim().to_ascii_lowercase();
    let format = if raw_format.is_empty() {
        "yaml".to_owned()
    } else {
        raw_format
    };
    if !matches!(format.as_str(), "yaml" | "text" | "mrs") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "unsupported ruleset format '{}' for '{id}'; expected 'yaml', 'text', or 'mrs'",
                rule.format
            ),
        ));
    }

    if rule.interval == Some(0) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("ruleset '{id}' interval must be greater than zero"),
        ));
    }

    let url = trim_optional(rule.url);
    let path = trim_optional(rule.path);

    match source.as_str() {
        "http" => {
            if format == "mrs" && behavior == "classical" {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "ruleset '{id}': Mihomo does not support format 'mrs' with behavior 'classical'"
                    ),
                ));
            }
            if path.is_some() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "HTTP ruleset '{id}' cannot specify a custom cache path; cache paths are managed under 'rulesets/'"
                    ),
                ));
            }
            if !rule.payload.is_empty() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("HTTP ruleset '{id}' must not define inline payload"),
                ));
            }
            let valid_url = validate_http_url(url.as_deref().ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("HTTP ruleset '{id}' requires a url"),
                )
            })?)?;
            Ok(RuleSet {
                id,
                name,
                category,
                source,
                behavior,
                format,
                url: Some(valid_url),
                path: None,
                payload: Vec::new(),
                interval: rule.interval,
                builtin,
            })
        }
        "file" => {
            if format == "mrs" && behavior == "classical" {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "ruleset '{id}': Mihomo does not support format 'mrs' with behavior 'classical'"
                    ),
                ));
            }
            if url.is_some() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("file ruleset '{id}' must not define a url"),
                ));
            }
            if !rule.payload.is_empty() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("file ruleset '{id}' must not define inline payload"),
                ));
            }
            let raw_path = path.ok_or_else(|| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("file ruleset '{id}' requires a local file path"),
                )
            })?;
            if raw_path.chars().any(|ch| ch.is_control()) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("file ruleset '{id}' path contains invalid control characters"),
                ));
            }
            let checked_path = if allow_external_file_path {
                raw_path
            } else {
                validate_managed_ruleset_path(&raw_path)?
            };
            Ok(RuleSet {
                id,
                name,
                category,
                source,
                behavior,
                format,
                url: None,
                path: Some(checked_path),
                payload: Vec::new(),
                interval: rule.interval,
                builtin,
            })
        }
        "inline" => {
            if format != "yaml" {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "inline ruleset '{id}' does not support format '{format}'; inline payloads use YAML"
                    ),
                ));
            }
            if url.is_some() || path.is_some() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("inline ruleset '{id}' must not define url or path"),
                ));
            }
            let payload = validate_inline_payload(&behavior, rule.payload)?;
            Ok(RuleSet {
                id,
                name,
                category,
                source,
                behavior,
                format,
                url: None,
                path: None,
                payload,
                interval: None,
                builtin,
            })
        }
        _ => unreachable!("source already validated"),
    }
}

fn load_builtin_rulesets() -> Result<Vec<RuleSet>, AppError> {
    let entries: Vec<CatalogRuleSetEntry> =
        serde_json::from_str(BUILTIN_CATALOG_JSON).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("invalid built-in ruleset catalog: {error}"),
            )
        })?;

    let mut builtins = Vec::with_capacity(entries.len() + 1);
    let mut seen_ids = HashSet::new();
    for entry in entries {
        let mut payload = entry.payload;
        if entry.id.trim() == PRIVATE_RULESET_ID
            && entry.source.trim().eq_ignore_ascii_case("inline")
            && payload.is_empty()
        {
            payload = default_private_payload();
        }
        let ruleset = normalize_and_validate_ruleset(
            RuleSet {
                id: entry.id,
                name: entry.name,
                category: entry.category,
                source: entry.source,
                behavior: entry.behavior,
                format: entry.format,
                url: entry.url,
                path: entry.path,
                payload,
                interval: entry.interval,
                builtin: true,
            },
            true,
            false,
        )?;
        if !seen_ids.insert(ruleset.id.clone()) {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("duplicate built-in ruleset id '{}'", ruleset.id),
            ));
        }
        builtins.push(ruleset);
    }

    if !seen_ids.contains(PRIVATE_RULESET_ID) {
        builtins.insert(0, default_private_ruleset());
    }

    Ok(builtins)
}

fn load_custom_rulesets(
    paths: &DataPaths,
    builtin_ids: &HashSet<String>,
) -> Result<Vec<RuleSet>, AppError> {
    let file_path = rulesets_file(paths);
    let bytes = match read_bounded(&file_path, RULESETS_FILE_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(storage_error(error)),
    };
    let parsed: StoredRuleSetsFile = serde_json::from_slice(&bytes).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to parse {}: {error}", RULESETS_FILENAME),
        )
    })?;
    let raw_list = match parsed {
        StoredRuleSetsFile::Wrapped(stored) => stored.rulesets,
        StoredRuleSetsFile::List(list) => list,
    };

    let mut custom = Vec::with_capacity(raw_list.len());
    let mut seen_ids = HashSet::new();
    for rule in raw_list {
        let validated = normalize_and_validate_ruleset(rule, false, false)?;
        if builtin_ids.contains(&validated.id) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "custom ruleset '{}' conflicts with a built-in ruleset id",
                    validated.id
                ),
            ));
        }
        if !seen_ids.insert(validated.id.clone()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("duplicate custom ruleset id '{}'", validated.id),
            ));
        }
        custom.push(validated);
    }
    Ok(custom)
}

fn save_custom_rulesets(paths: &DataPaths, rulesets: &[RuleSet]) -> Result<(), AppError> {
    let payload = StoredRuleSets {
        version: RULESETS_STORE_VERSION,
        rulesets: rulesets.to_vec(),
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(storage_error)?;
    if bytes.len() > RULESETS_FILE_LIMIT {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "{RULESETS_FILENAME} exceeds {RULESETS_FILE_LIMIT} byte storage limit ({} bytes)",
                bytes.len()
            ),
        ));
    }
    fs::create_dir_all(paths.config_dir()).map_err(storage_error)?;
    atomic_write_private(&rulesets_file(paths), &bytes).map_err(storage_error)
}

fn read_user_ruleset_file(src: &Path) -> Result<Vec<u8>, AppError> {
    let meta = fs::metadata(src).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            AppError::new(
                ErrorCode::NotFound,
                format!("ruleset source file '{}' not found", src.display()),
            )
        } else {
            storage_error(error)
        }
    })?;
    if !meta.is_file() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("ruleset source '{}' is not a regular file", src.display()),
        ));
    }
    if meta.len() == 0 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "rule set file is empty",
        ));
    }
    if meta.len() > MAX_RULESET_FILE_BYTES as u64 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "ruleset source file exceeds {} MiB limit",
                MAX_RULESET_FILE_BYTES / (1024 * 1024)
            ),
        ));
    }
    read_bounded(src, MAX_RULESET_FILE_BYTES).map_err(storage_error)
}

fn write_private_ruleset_copy(
    paths: &DataPaths,
    managed_rel_path: &str,
    bytes: &[u8],
) -> Result<(), AppError> {
    validate_managed_ruleset_path(managed_rel_path)?;
    paths.ensure_private_runtime_dir().map_err(storage_error)?;
    DataPaths::ensure_private_dir(&mihomo_rulesets_dir(paths)).map_err(storage_error)?;
    let destination = paths.mihomo_work_dir().join(managed_rel_path);
    atomic_write_private(&destination, bytes).map_err(storage_error)
}

fn remove_unreferenced_managed_file(
    paths: &DataPaths,
    rel_path: &str,
    remaining_rulesets: &[RuleSet],
) {
    if !is_managed_ruleset_path(rel_path) {
        return;
    }
    let still_referenced = remaining_rulesets
        .iter()
        .any(|rule| rule.source == "file" && rule.path.as_deref() == Some(rel_path));
    if !still_referenced {
        let _ = fs::remove_file(paths.mihomo_work_dir().join(rel_path));
    }
}

/// Load all built-in rulesets (including `private` and `assets/rulesets/catalog.json`)
/// merged with user custom rulesets from `config/rulesets.json`.
pub fn load(paths: &DataPaths) -> Result<Vec<RuleSet>, AppError> {
    let mut rulesets = load_builtin_rulesets()?;
    let builtin_ids: HashSet<String> = rulesets.iter().map(|rule| rule.id.clone()).collect();
    let custom = load_custom_rulesets(paths, &builtin_ids)?;
    rulesets.extend(custom);
    Ok(rulesets)
}

/// Create or update a user custom ruleset in `config/rulesets.json` (atomic `0600`).
///
/// For `file` rulesets, privately copies the user-selected local file (`0600`) into
/// `<mihomo_work_dir>/rulesets/` and stores only the managed relative path.
pub fn upsert(paths: &DataPaths, rule: RuleSet) -> Result<(), AppError> {
    let builtins = load_builtin_rulesets()?;
    let builtin_ids: HashSet<String> = builtins.iter().map(|item| item.id.clone()).collect();

    let mut normalized = normalize_and_validate_ruleset(rule, false, true)?;
    if builtin_ids.contains(&normalized.id) {
        return Err(AppError::new(
            ErrorCode::Conflict,
            format!("cannot overwrite built-in ruleset '{}'", normalized.id),
        ));
    }

    let mut custom = load_custom_rulesets(paths, &builtin_ids)?;
    let existing_index = custom.iter().position(|item| item.id == normalized.id);
    let previous_managed_path = existing_index.and_then(|idx| {
        if custom[idx].source == "file" {
            custom[idx].path.clone()
        } else {
            None
        }
    });

    if normalized.source == "file" {
        let raw_path = normalized.path.as_deref().ok_or_else(|| {
            AppError::new(ErrorCode::InvalidInput, "file ruleset requires a path")
        })?;

        let reusing_existing_copy =
            previous_managed_path.as_deref() == Some(raw_path) && is_managed_ruleset_path(raw_path);
        let bytes = if reusing_existing_copy {
            let existing_disk_path = paths.mihomo_work_dir().join(raw_path);
            read_user_ruleset_file(&existing_disk_path)?
        } else {
            read_user_ruleset_file(Path::new(raw_path))?
        };

        let target_rel = file_cache_path(
            &normalized.id,
            &normalized.behavior,
            &normalized.format,
            &bytes,
        );
        if !reusing_existing_copy || target_rel != raw_path {
            write_private_ruleset_copy(paths, &target_rel, &bytes)?;
        }
        normalized.path = Some(target_rel);
    }

    if let Some(index) = existing_index {
        custom[index] = normalized;
    } else {
        custom.push(normalized);
    }

    save_custom_rulesets(paths, &custom)?;

    // Generated profiles and their rollback snapshots keep using the previous content-addressed file.
    Ok(())
}

/// Delete a user custom ruleset from `config/rulesets.json` and clean up any unreferenced
/// private `file` copy under `<mihomo_work_dir>/rulesets/`.
pub fn delete(paths: &DataPaths, id: &str) -> Result<(), AppError> {
    let id = validate_ruleset_id(id)?;
    let builtins = load_builtin_rulesets()?;
    let builtin_ids: HashSet<String> = builtins.iter().map(|item| item.id.clone()).collect();
    if builtin_ids.contains(&id) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("built-in ruleset '{id}' cannot be deleted"),
        ));
    }

    let mut custom = load_custom_rulesets(paths, &builtin_ids)?;
    let Some(index) = custom.iter().position(|item| item.id == id) else {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("ruleset '{id}' not found"),
        ));
    };
    let removed = custom.remove(index);
    save_custom_rulesets(paths, &custom)?;

    if removed.source == "file"
        && let Some(old_rel) = removed.path.as_deref()
    {
        remove_unreferenced_managed_file(paths, old_rel, &custom);
    }
    Ok(())
}

fn extract_routing_context(root: &Mapping) -> (Option<String>, HashSet<String>, HashSet<String>) {
    let mut primary_group: Option<String> = None;
    let mut valid_groups = HashSet::new();
    if let Some(groups) = root
        .get(yaml_key("proxy-groups"))
        .and_then(Value::as_sequence)
    {
        for item in groups {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            let Some(name) = map_get_str(map, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            if primary_group.is_none() {
                primary_group = Some(name.to_owned());
            }
            valid_groups.insert(name.to_owned());
        }
    }

    let mut valid_proxies = HashSet::new();
    if let Some(proxies) = root.get(yaml_key("proxies")).and_then(Value::as_sequence) {
        for item in proxies {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            if let Some(name) = map_get_str(map, "name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                valid_proxies.insert(name.to_owned());
            }
        }
    }

    (primary_group, valid_groups, valid_proxies)
}

fn resolve_rule_target(
    raw_target: &str,
    valid_groups: &HashSet<String>,
    valid_proxies: &HashSet<String>,
    field_label: &str,
) -> Result<String, AppError> {
    let target = validate_rule_target(raw_target)?;
    if valid_groups.contains(&target) || valid_proxies.contains(&target) {
        return Ok(target);
    }
    if is_builtin_rule_target(&target) {
        return Ok(target.to_ascii_uppercase());
    }
    Err(AppError::new(
        ErrorCode::InvalidInput,
        format!(
            "{field_label} '{target}' does not match any proxy group, proxy, or built-in policy"
        ),
    ))
}

fn resolve_download_proxy(
    raw_proxy: Option<&str>,
    valid_groups: &HashSet<String>,
    valid_proxies: &HashSet<String>,
    field_label: &str,
) -> Result<Option<String>, AppError> {
    let Some(trimmed) = raw_proxy.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let proxy = validate_rule_target(trimmed)?;
    if valid_groups.contains(&proxy) || valid_proxies.contains(&proxy) {
        return Ok(Some(proxy));
    }
    if proxy.eq_ignore_ascii_case("DIRECT") {
        return Ok(Some("DIRECT".to_owned()));
    }
    Err(AppError::new(
        ErrorCode::InvalidInput,
        format!("{field_label} '{proxy}' must be a valid proxy group, proxy name, or 'DIRECT'"),
    ))
}

fn build_inline_single_rule(raw_rule: &str, target: &str) -> Result<String, AppError> {
    let trimmed = raw_rule.trim();
    if trimmed.is_empty() || trimmed.chars().any(|ch| ch.is_control()) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "inline route 'rule' must be a non-empty single-line targetless rule",
        ));
    }

    let tokens = split_rule_tokens(trimmed);
    if tokens.len() < 2 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "invalid inline route rule '{trimmed}'; expected '<TYPE>,<PATTERN>[,no-resolve]'"
            ),
        ));
    }

    let kind = tokens[0].trim().to_ascii_uppercase();
    let valid_kind = !kind.is_empty()
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-');
    if !valid_kind {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "invalid rule type '{}' in inline route rule '{trimmed}'",
                tokens[0].trim()
            ),
        ));
    }
    if matches!(kind.as_str(), "MATCH" | "FINAL") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "inline route 'rule' cannot be MATCH/FINAL; configure 'fallback' instead",
        ));
    }
    if kind == "RULE-SET" {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "use the 'ruleset' field instead of inline 'RULE-SET' rule",
        ));
    }

    let pattern = tokens[1].trim();
    if pattern.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("missing pattern in inline route rule '{trimmed}'"),
        ));
    }

    match tokens.len() {
        2 => Ok(format!("{kind},{pattern},{target}")),
        3 => {
            let option = tokens[2].trim();
            if option.eq_ignore_ascii_case("no-resolve") || option.eq_ignore_ascii_case("src") {
                Ok(format!(
                    "{kind},{pattern},{target},{}",
                    option.to_ascii_lowercase()
                ))
            } else {
                Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!(
                        "inline route rule '{trimmed}' must not include a policy target; set 'target' separately (only trailing 'no-resolve' or 'src' is allowed)"
                    ),
                ))
            }
        }
        _ => Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "inline route rule '{trimmed}' has too many comma-separated segments; omit policy target"
            ),
        )),
    }
}

fn build_provider_mapping(
    ruleset: &RuleSet,
    effective_download_proxy: Option<&str>,
    paths: &DataPaths,
) -> Result<Mapping, AppError> {
    let mut provider = Mapping::new();
    match ruleset.source.as_str() {
        "http" => {
            let url = ruleset.url.as_deref().ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("HTTP ruleset '{}' is missing url", ruleset.id),
                )
            })?;
            let cache_path = http_cache_path(&ruleset.id, &ruleset.behavior, &ruleset.format, url);
            let interval = ruleset.interval.unwrap_or(DEFAULT_HTTP_INTERVAL);

            provider.insert(yaml_key("type"), Value::String("http".to_owned()));
            provider.insert(
                yaml_key("behavior"),
                Value::String(ruleset.behavior.clone()),
            );
            provider.insert(yaml_key("format"), Value::String(ruleset.format.clone()));
            provider.insert(yaml_key("url"), Value::String(url.to_owned()));
            provider.insert(yaml_key("path"), Value::String(cache_path));
            provider.insert(yaml_key("interval"), Value::Number(interval.into()));
            if let Some(proxy) = effective_download_proxy {
                provider.insert(yaml_key("proxy"), Value::String(proxy.to_owned()));
            }
        }
        "file" => {
            let managed_path = ruleset
                .path
                .as_deref()
                .ok_or_else(|| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("file ruleset '{}' is missing managed path", ruleset.id),
                    )
                })
                .and_then(validate_managed_ruleset_path)?;
            // Read-only existence check: never write/copy files during preview or apply_routing.
            let disk_path = paths.mihomo_work_dir().join(&managed_path);
            if !disk_path.is_file() {
                return Err(AppError::new(
                    ErrorCode::NotFound,
                    format!(
                        "private ruleset file for '{}' is missing at '{}'; re-import the ruleset file",
                        ruleset.id, managed_path
                    ),
                ));
            }
            provider.insert(yaml_key("type"), Value::String("file".to_owned()));
            provider.insert(
                yaml_key("behavior"),
                Value::String(ruleset.behavior.clone()),
            );
            provider.insert(yaml_key("format"), Value::String(ruleset.format.clone()));
            provider.insert(yaml_key("path"), Value::String(managed_path));
            if let Some(interval) = ruleset.interval {
                provider.insert(yaml_key("interval"), Value::Number(interval.into()));
            }
        }
        "inline" => {
            provider.insert(yaml_key("type"), Value::String("inline".to_owned()));
            provider.insert(
                yaml_key("behavior"),
                Value::String(ruleset.behavior.clone()),
            );
            provider.insert(
                yaml_key("payload"),
                Value::Sequence(ruleset.payload.iter().cloned().map(Value::String).collect()),
            );
        }
        other => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("unsupported ruleset source '{other}' for '{}'", ruleset.id),
            ));
        }
    }
    Ok(provider)
}

/// Apply `ComposedRouting` onto a Mihomo YAML root mapping (`rule-providers` and `rules`).
///
/// Purely read-only on disk (safe for previews): validates rule targets, download proxies,
/// ruleset definitions, emits ordered `RULE-SET`/inline rules and a single trailing `MATCH`,
/// and falls back to the offline `private -> DIRECT` + `MATCH,<primary>` default when both
/// `rules` and `fallback` are empty.
pub fn apply_routing(
    root: &mut Mapping,
    routing: &ComposedRouting,
    paths: &DataPaths,
) -> Result<(), AppError> {
    let (primary_group, valid_groups, valid_proxies) = extract_routing_context(root);
    let global_download_proxy = resolve_download_proxy(
        routing.download_proxy.as_deref(),
        &valid_groups,
        &valid_proxies,
        "download_proxy",
    )?;

    let ruleset_list = load(paths)?;
    let rulesets_by_id: HashMap<String, RuleSet> = ruleset_list
        .into_iter()
        .map(|ruleset| (ruleset.id.clone(), ruleset))
        .collect();

    let mut providers = Mapping::new();
    let mut http_provider_proxies: HashMap<String, String> = HashMap::new();
    let mut rules: Vec<String> = Vec::new();

    // Offline default when routing is completely uninitialized (empty rules & empty fallback).
    if routing.rules.is_empty() && routing.fallback.trim().is_empty() {
        let private = rulesets_by_id
            .get(PRIVATE_RULESET_ID)
            .cloned()
            .unwrap_or_else(default_private_ruleset);
        let provider = build_provider_mapping(&private, None, paths)?;
        providers.insert(yaml_key(&private.id), Value::Mapping(provider));
        rules.push(format!("RULE-SET,{},DIRECT", private.id));
        let fallback_target = primary_group.unwrap_or_else(|| "DIRECT".to_owned());
        rules.push(format!("MATCH,{fallback_target}"));
    } else {
        let fallback_target = resolve_rule_target(
            &routing.fallback,
            &valid_groups,
            &valid_proxies,
            "fallback target",
        )?;

        for (index, route) in routing.rules.iter().enumerate() {
            let route_target = resolve_rule_target(
                &route.target,
                &valid_groups,
                &valid_proxies,
                &format!("route[{index}] target"),
            )?;
            let route_download_proxy = resolve_download_proxy(
                route.download_proxy.as_deref(),
                &valid_groups,
                &valid_proxies,
                &format!("route[{index}] download_proxy"),
            )?;

            let ruleset_id = route
                .ruleset
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let inline_rule = route
                .rule
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match (ruleset_id, inline_rule) {
                (Some(_), Some(_)) => {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("route[{index}] cannot specify both 'ruleset' and 'rule'"),
                    ));
                }
                (None, None) => {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!("route[{index}] must specify either 'ruleset' or 'rule'"),
                    ));
                }
                (Some(id), None) => {
                    let ruleset = rulesets_by_id.get(id).ok_or_else(|| {
                        AppError::new(
                            ErrorCode::NotFound,
                            format!("route[{index}] references unknown ruleset '{id}'"),
                        )
                    })?;

                    let effective_proxy = if ruleset.source == "http" {
                        let resolved = route_download_proxy
                            .or_else(|| global_download_proxy.clone())
                            .or_else(|| primary_group.clone())
                            .unwrap_or_else(|| "DIRECT".to_owned());
                        if let Some(existing_proxy) = http_provider_proxies.get(&ruleset.id)
                            && existing_proxy != &resolved
                        {
                            return Err(AppError::new(
                                ErrorCode::InvalidInput,
                                format!(
                                    "ruleset '{}' is referenced with conflicting download_proxy values ('{}' vs '{}')",
                                    ruleset.id, existing_proxy, resolved
                                ),
                            ));
                        }
                        http_provider_proxies.insert(ruleset.id.clone(), resolved.clone());
                        Some(resolved)
                    } else {
                        None
                    };

                    let provider_key = yaml_key(&ruleset.id);
                    if !providers.contains_key(&provider_key) {
                        let provider =
                            build_provider_mapping(ruleset, effective_proxy.as_deref(), paths)?;
                        providers.insert(provider_key, Value::Mapping(provider));
                    }

                    rules.push(format!("RULE-SET,{},{route_target}", ruleset.id));
                }
                (None, Some(raw_rule)) => {
                    let assembled = build_inline_single_rule(raw_rule, &route_target)?;
                    rules.push(assembled);
                }
            }
        }

        rules.push(format!("MATCH,{fallback_target}"));
    }

    if providers.is_empty() {
        root.remove(yaml_key("rule-providers"));
    } else {
        root.insert(yaml_key("rule-providers"), Value::Mapping(providers));
    }
    root.insert(
        yaml_key("rules"),
        Value::Sequence(rules.into_iter().map(Value::String).collect()),
    );

    Ok(())
}

fn ruleset_route(id: &str, target: &str) -> ComposedRoute {
    ComposedRoute {
        ruleset: Some(id.to_owned()),
        rule: None,
        target: target.to_owned(),
        download_proxy: None,
    }
}

/// Built-in routing templates (`basic`, `domestic`, `on_demand`, `custom`) using default
/// primary group `"Proxy"`. Applying a template yields an owned `ComposedRouting` the user
/// can freely customize.
pub fn templates() -> Vec<(String, ComposedRouting)> {
    vec![
        (
            "basic".to_owned(),
            ComposedRouting {
                download_proxy: None,
                rules: vec![ruleset_route(PRIVATE_RULESET_ID, "DIRECT")],
                fallback: DEFAULT_PRIMARY_GROUP.to_owned(),
            },
        ),
        (
            "domestic".to_owned(),
            ComposedRouting {
                download_proxy: None,
                rules: vec![
                    ruleset_route(PRIVATE_RULESET_ID, "DIRECT"),
                    ruleset_route("ads", "REJECT"),
                    ruleset_route("openai", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("anthropic", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("github", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("google", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("telegram", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("netflix", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("cn-domain", "DIRECT"),
                    ruleset_route("cn-ip", "DIRECT"),
                ],
                fallback: DEFAULT_PRIMARY_GROUP.to_owned(),
            },
        ),
        (
            "on_demand".to_owned(),
            ComposedRouting {
                download_proxy: None,
                rules: vec![
                    ruleset_route(PRIVATE_RULESET_ID, "DIRECT"),
                    ruleset_route("ads", "REJECT"),
                    ruleset_route("openai", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("anthropic", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("github", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("google", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("telegram", DEFAULT_PRIMARY_GROUP),
                    ruleset_route("netflix", DEFAULT_PRIMARY_GROUP),
                ],
                fallback: "DIRECT".to_owned(),
            },
        ),
        (
            "custom".to_owned(),
            ComposedRouting {
                download_proxy: None,
                rules: Vec::new(),
                fallback: DEFAULT_PRIMARY_GROUP.to_owned(),
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_data_paths(label: &str) -> (PathBuf, DataPaths) {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root = std::env::temp_dir().join(format!(
            "verge-rulesets-{label}-{}-{}",
            std::process::id(),
            hex::encode(nonce)
        ));
        let paths = DataPaths::new(&root);
        (root, paths)
    }

    fn sample_root() -> Mapping {
        let mut root = Mapping::new();
        let mut proxy = Mapping::new();
        proxy.insert(yaml_key("name"), Value::String("HK-01".to_owned()));
        proxy.insert(yaml_key("type"), Value::String("ss".to_owned()));
        root.insert(
            yaml_key("proxies"),
            Value::Sequence(vec![Value::Mapping(proxy)]),
        );

        let mut primary = Mapping::new();
        primary.insert(yaml_key("name"), Value::String("Proxy".to_owned()));
        primary.insert(yaml_key("type"), Value::String("select".to_owned()));
        primary.insert(
            yaml_key("proxies"),
            Value::Sequence(vec![Value::String("HK-01".to_owned())]),
        );

        let mut auto = Mapping::new();
        auto.insert(yaml_key("name"), Value::String("Auto".to_owned()));
        auto.insert(yaml_key("type"), Value::String("url-test".to_owned()));
        auto.insert(
            yaml_key("proxies"),
            Value::Sequence(vec![Value::String("HK-01".to_owned())]),
        );

        root.insert(
            yaml_key("proxy-groups"),
            Value::Sequence(vec![Value::Mapping(primary), Value::Mapping(auto)]),
        );
        root
    }

    fn sample_http_ruleset(id: &str) -> RuleSet {
        RuleSet {
            id: id.to_owned(),
            name: "Corp Domains".to_owned(),
            category: "custom".to_owned(),
            source: "http".to_owned(),
            behavior: "domain".to_owned(),
            format: "mrs".to_owned(),
            url: Some("https://rules.example.com/corp.mrs".to_owned()),
            path: None,
            payload: Vec::new(),
            interval: Some(3600),
            builtin: false,
        }
    }

    #[test]
    fn load_contains_builtin_private_inline_classical() {
        let (root_dir, paths) = temp_data_paths("builtins");
        let list = load(&paths).unwrap();
        let private = list
            .iter()
            .find(|item| item.id == PRIVATE_RULESET_ID)
            .expect("private built-in ruleset must exist");
        assert!(private.builtin);
        assert_eq!(private.source, "inline");
        assert_eq!(private.behavior, "classical");
        assert!(!private.payload.is_empty());
        let _ = fs::remove_dir_all(root_dir);
    }

    #[test]
    fn upsert_delete_and_mihomo_validation_constraints() {
        let (root_dir, paths) = temp_data_paths("crud");

        upsert(&paths, sample_http_ruleset("corp")).unwrap();
        let stored_path = rulesets_file(&paths);
        assert!(stored_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&stored_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = load(&paths).unwrap();
        let corp = loaded.iter().find(|r| r.id == "corp").unwrap();
        assert!(!corp.builtin);
        assert_eq!(corp.format, "mrs");

        // Mihomo forbids mrs + classical.
        let mut bad_mrs = sample_http_ruleset("bad-mrs");
        bad_mrs.behavior = "classical".to_owned();
        assert_eq!(
            upsert(&paths, bad_mrs).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        // HTTP rulesets must not accept arbitrary user paths.
        let mut bad_path = sample_http_ruleset("bad-path");
        bad_path.path = Some("/tmp/arbitrary.mrs".to_owned());
        assert_eq!(
            upsert(&paths, bad_path).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        // Built-in rulesets cannot be overwritten or deleted.
        let mut collide_private = sample_http_ruleset(PRIVATE_RULESET_ID);
        collide_private.id = PRIVATE_RULESET_ID.to_owned();
        assert_eq!(
            upsert(&paths, collide_private).unwrap_err().code,
            ErrorCode::Conflict
        );
        assert_eq!(
            delete(&paths, PRIVATE_RULESET_ID).unwrap_err().code,
            ErrorCode::InvalidInput
        );

        delete(&paths, "corp").unwrap();
        assert_eq!(
            delete(&paths, "corp").unwrap_err().code,
            ErrorCode::NotFound
        );
        let _ = fs::remove_dir_all(root_dir);
    }

    #[test]
    fn file_ruleset_copies_privately_on_upsert_and_preview_does_not_write() {
        let (root_dir, paths) = temp_data_paths("file");
        fs::create_dir_all(&root_dir).unwrap();
        let user_src = root_dir.join("selected-rules.yaml");
        fs::write(&user_src, "payload:\n  - '+.internal.example'\n").unwrap();

        let file_rule = RuleSet {
            id: "corp-file".to_owned(),
            name: "Corp File".to_owned(),
            category: "custom".to_owned(),
            source: "file".to_owned(),
            behavior: "domain".to_owned(),
            format: "yaml".to_owned(),
            url: None,
            path: Some(user_src.to_string_lossy().into_owned()),
            payload: Vec::new(),
            interval: None,
            builtin: false,
        };
        upsert(&paths, file_rule.clone()).unwrap();

        let loaded = load(&paths).unwrap();
        let saved = loaded.iter().find(|r| r.id == "corp-file").unwrap();
        let managed = saved.path.as_deref().unwrap();
        assert!(managed.starts_with("rulesets/corp-file-"));
        let copied_disk_path = paths.mihomo_work_dir().join(managed);
        assert!(copied_disk_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&copied_disk_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let original = fs::read(&copied_disk_path).unwrap();
        fs::write(&user_src, "payload: ['+.new.example']").unwrap();
        upsert(&paths, file_rule).unwrap();
        assert_eq!(fs::read(&copied_disk_path).unwrap(), original);

        // Apply routing on a fresh DataPaths with an HTTP ruleset must not write to disk.
        let (preview_dir, preview_paths) = temp_data_paths("preview-ro");
        upsert(&preview_paths, sample_http_ruleset("corp")).unwrap();
        assert!(!preview_paths.mihomo_work_dir().exists());
        let mut root = sample_root();
        let routing = ComposedRouting {
            download_proxy: None,
            rules: vec![ruleset_route("corp", "Proxy")],
            fallback: "Proxy".to_owned(),
        };
        apply_routing(&mut root, &routing, &preview_paths).unwrap();
        assert!(!preview_paths.mihomo_work_dir().exists());

        let _ = fs::remove_dir_all(root_dir);
        let _ = fs::remove_dir_all(preview_dir);
    }

    #[test]
    fn apply_routing_handles_download_proxy_precedence_inline_rules_and_offline_default() {
        let (root_dir, paths) = temp_data_paths("apply");
        upsert(&paths, sample_http_ruleset("corp")).unwrap();
        upsert(&paths, sample_http_ruleset("corp2")).unwrap();

        let mut root = sample_root();
        let routing = ComposedRouting {
            download_proxy: Some("Auto".to_owned()),
            rules: vec![
                ruleset_route(PRIVATE_RULESET_ID, "DIRECT"),
                ruleset_route("corp", "HK-01"),
                ComposedRoute {
                    ruleset: Some("corp2".to_owned()),
                    rule: None,
                    target: "Proxy".to_owned(),
                    download_proxy: Some("DIRECT".to_owned()),
                },
                ComposedRoute {
                    ruleset: None,
                    rule: Some("DOMAIN-SUFFIX,example.com".to_owned()),
                    target: "Auto".to_owned(),
                    download_proxy: None,
                },
                ComposedRoute {
                    ruleset: None,
                    rule: Some("IP-CIDR,203.0.113.0/24,no-resolve".to_owned()),
                    target: "DIRECT".to_owned(),
                    download_proxy: None,
                },
            ],
            fallback: "Proxy".to_owned(),
        };

        apply_routing(&mut root, &routing, &paths).unwrap();
        let providers = root
            .get(yaml_key("rule-providers"))
            .and_then(Value::as_mapping)
            .unwrap();
        let corp_p = providers
            .get(yaml_key("corp"))
            .and_then(Value::as_mapping)
            .unwrap();
        assert_eq!(map_get_str(corp_p, "proxy"), Some("Auto"));
        let corp_path = map_get_str(corp_p, "path").unwrap().to_owned();
        assert!(corp_path.starts_with("rulesets/corp-"));
        assert!(corp_path.ends_with(".mrs"));

        let corp2_p = providers
            .get(yaml_key("corp2"))
            .and_then(Value::as_mapping)
            .unwrap();
        assert_eq!(map_get_str(corp2_p, "proxy"), Some("DIRECT"));

        let rules: Vec<&str> = root
            .get(yaml_key("rules"))
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "RULE-SET,private,DIRECT",
                "RULE-SET,corp,HK-01",
                "RULE-SET,corp2,Proxy",
                "DOMAIN-SUFFIX,example.com,Auto",
                "IP-CIDR,203.0.113.0/24,DIRECT,no-resolve",
                "MATCH,Proxy",
            ]
        );

        // Deterministic shared cache path when default download_proxy falls back to primary group.
        let mut root2 = sample_root();
        let routing_default = ComposedRouting {
            download_proxy: None,
            rules: vec![ruleset_route("corp", "Proxy")],
            fallback: "Proxy".to_owned(),
        };
        apply_routing(&mut root2, &routing_default, &paths).unwrap();
        let corp_p2 = root2
            .get(yaml_key("rule-providers"))
            .and_then(Value::as_mapping)
            .unwrap()
            .get(yaml_key("corp"))
            .and_then(Value::as_mapping)
            .unwrap();
        assert_eq!(map_get_str(corp_p2, "proxy"), Some("Proxy"));
        assert_eq!(map_get_str(corp_p2, "path"), Some(corp_path.as_str()));

        // Offline default when rules and fallback are both empty.
        let mut root_offline = sample_root();
        let empty = ComposedRouting {
            download_proxy: None,
            rules: Vec::new(),
            fallback: String::new(),
        };
        apply_routing(&mut root_offline, &empty, &paths).unwrap();
        let offline_rules: Vec<&str> = root_offline
            .get(yaml_key("rules"))
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            offline_rules,
            vec!["RULE-SET,private,DIRECT", "MATCH,Proxy"]
        );

        // Reject invalid target, invalid download_proxy, and non-XOR route.
        let bad_target = ComposedRouting {
            download_proxy: None,
            rules: vec![ruleset_route(PRIVATE_RULESET_ID, "MissingGroup")],
            fallback: "Proxy".to_owned(),
        };
        assert_eq!(
            apply_routing(&mut sample_root(), &bad_target, &paths)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        let bad_dl = ComposedRouting {
            download_proxy: Some("REJECT".to_owned()),
            rules: vec![ruleset_route("corp", "Proxy")],
            fallback: "Proxy".to_owned(),
        };
        assert_eq!(
            apply_routing(&mut sample_root(), &bad_dl, &paths)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        let bad_xor = ComposedRouting {
            download_proxy: None,
            rules: vec![ComposedRoute {
                ruleset: Some(PRIVATE_RULESET_ID.to_owned()),
                rule: Some("DOMAIN-SUFFIX,example.com".to_owned()),
                target: "DIRECT".to_owned(),
                download_proxy: None,
            }],
            fallback: "Proxy".to_owned(),
        };
        assert_eq!(
            apply_routing(&mut sample_root(), &bad_xor, &paths)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );

        let _ = fs::remove_dir_all(root_dir);
    }

    #[test]
    fn templates_expose_four_editable_presets() {
        let presets = templates();
        let names: Vec<&str> = presets.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["basic", "domestic", "on_demand", "custom"]);

        let (root_dir, paths) = temp_data_paths("templates");
        let (_, mut basic) = presets.into_iter().next().unwrap();
        basic.rules.push(ComposedRoute {
            ruleset: None,
            rule: Some("DOMAIN-SUFFIX,internal.test".to_owned()),
            target: "DIRECT".to_owned(),
            download_proxy: None,
        });
        let mut root = sample_root();
        apply_routing(&mut root, &basic, &paths).unwrap();
        let rules: Vec<&str> = root
            .get(yaml_key("rules"))
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            rules,
            vec![
                "RULE-SET,private,DIRECT",
                "DOMAIN-SUFFIX,internal.test,DIRECT",
                "MATCH,Proxy",
            ]
        );
        let _ = fs::remove_dir_all(root_dir);
    }
}
