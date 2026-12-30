//! Minimal `profiles/<id>/lock.json` persistence, on-demand subscription diffing
//! (`previous.yaml` vs `source.yaml`), and unique-match selector auto-reselection.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs, io,
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::{AppError, ErrorCode};

use super::{
    atomic_write_private,
    nodes::{allocate_unique_node_id_from_set, is_valid_node_id},
    read_bounded, storage_error,
};

pub const PROFILE_LOCK_VERSION: u32 = 1;
pub const PROFILE_LOCK_FILE_LIMIT: usize = 2 * 1024 * 1024;

/// Compact refresh metadata persisted at `profiles/<id>/lock.json`.
///
/// Refresh diffs and rename mappings are computed on demand from `previous.yaml`
/// and `source.yaml`. Remote/Local profiles persist their compact `node_ids`
/// (`proxy name -> 8-char lowercase hex ID`) mapping here; Composed profiles leave
/// `node_ids` empty (omitted from disk).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProfileLock {
    pub version: u32,
    pub source_sha256: String,
    pub refreshed_at: i64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_ids: BTreeMap<String, String>,
}

impl ProfileLock {
    pub fn for_source(source_bytes: &[u8], refreshed_at: i64) -> Self {
        Self {
            version: PROFILE_LOCK_VERSION,
            source_sha256: sha256_hex(source_bytes),
            refreshed_at,
            node_ids: BTreeMap::new(),
        }
    }

    pub fn for_source_with_node_ids(
        source_bytes: &[u8],
        refreshed_at: i64,
        node_ids: BTreeMap<String, String>,
    ) -> Self {
        Self {
            version: PROFILE_LOCK_VERSION,
            source_sha256: sha256_hex(source_bytes),
            refreshed_at,
            node_ids,
        }
    }
}

/// Compute lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn validate_profile_lock(lock: &ProfileLock) -> Result<(), AppError> {
    if lock.version != PROFILE_LOCK_VERSION {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "unsupported profile lock version: {} (expected {})",
                lock.version, PROFILE_LOCK_VERSION
            ),
        ));
    }
    if lock.source_sha256.trim().is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "profile lock source_sha256 must not be empty",
        ));
    }
    let mut seen_ids = HashSet::with_capacity(lock.node_ids.len());
    for (name, node_id) in &lock.node_ids {
        if name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "profile lock node_ids must not contain empty proxy names",
            ));
        }
        if !is_valid_node_id(node_id) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("profile lock node_ids entry '{name}' has invalid node_id '{node_id}'"),
            ));
        }
        if !seen_ids.insert(node_id.as_str()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("profile lock node_ids contains duplicate node_id '{node_id}'"),
            ));
        }
    }
    Ok(())
}

pub(crate) fn parse_profile_lock_bytes(bytes: &[u8]) -> Result<ProfileLock, AppError> {
    #[derive(Deserialize)]
    struct ProfileLockVersionHeader {
        version: u32,
    }
    let header: ProfileLockVersionHeader = serde_json::from_slice(bytes).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            super::format_serde_json_error("lock.json", &error),
        )
    })?;
    if header.version != PROFILE_LOCK_VERSION {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "unsupported profile lock version {} (expected {})",
                header.version, PROFILE_LOCK_VERSION
            ),
        ));
    }
    let lock: ProfileLock = serde_json::from_slice(bytes).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            super::format_serde_json_error("lock.json", &error),
        )
    })?;
    validate_profile_lock(&lock)?;
    Ok(lock)
}

/// Load and validate `profiles/<id>/lock.json` with a bounded read.
/// Returns `Ok(None)` when the file does not exist.
pub fn load_profile_lock(path: &Path) -> Result<Option<ProfileLock>, AppError> {
    let bytes = match read_bounded(path, PROFILE_LOCK_FILE_LIMIT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(storage_error(error)),
    };
    parse_profile_lock_bytes(&bytes).map(Some)
}

/// Validate and atomically write compact `profiles/<id>/lock.json` with `0600` permissions.
pub fn save_profile_lock(path: &Path, lock: &ProfileLock) -> Result<(), AppError> {
    validate_profile_lock(lock)?;
    let bytes = serde_json::to_vec(lock).map_err(storage_error)?;
    if bytes.len() > PROFILE_LOCK_FILE_LIMIT {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "profile lock exceeds {} byte storage limit ({} bytes)",
                PROFILE_LOCK_FILE_LIMIT,
                bytes.len()
            ),
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(storage_error)?;
    }
    atomic_write_private(path, &bytes).map_err(storage_error)
}

/// A proxy uniquely matched 1-to-1 by content fingerprint across a refresh.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RenamedProxy {
    pub old_name: String,
    pub new_name: String,
    pub content_fp: String,
}

/// On-demand proxy diff computed between `previous.yaml` and `source.yaml`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionDiff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub renamed: Vec<RenamedProxy>,
    pub modified_same_name: Vec<String>,
    pub unchanged: Vec<String>,
    pub ambiguous_fingerprints: Vec<String>,
}

impl SubscriptionDiff {
    pub fn has_changes(&self) -> bool {
        !self.added.is_empty()
            || !self.removed.is_empty()
            || !self.renamed.is_empty()
            || !self.modified_same_name.is_empty()
    }
}

/// Built-in canonical proxy content fingerprint (`sha256:<hex>`).
///
/// Excludes `name` and `dialer-proxy` so display renames and proxy-chaining
/// metadata do not alter content identity. Normalizes `type` to lowercase and
/// numeric string `port` values to integer, and encodes nested mappings in
/// deterministic sorted-key order.
pub fn default_proxy_content_fingerprint(proxy: &serde_yaml::Mapping) -> String {
    let mut canonical = Vec::new();
    encode_canonical_proxy_mapping(&mut canonical, proxy);
    format!("sha256:{}", sha256_hex(&canonical))
}

fn encode_str(out: &mut Vec<u8>, text: &str) {
    out.push(b'S');
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn encode_u64(out: &mut Vec<u8>, value: u64) {
    out.push(b'U');
    out.extend_from_slice(&value.to_le_bytes());
}

fn encode_canonical_proxy_mapping(out: &mut Vec<u8>, proxy: &serde_yaml::Mapping) {
    let mut entries: Vec<(Vec<u8>, Option<&str>, &serde_yaml::Value)> =
        Vec::with_capacity(proxy.len());
    for (key, value) in proxy {
        let key_str = key.as_str();
        if matches!(key_str, Some("name" | "dialer-proxy")) {
            continue;
        }
        let mut key_buf = Vec::new();
        encode_canonical_value(&mut key_buf, key);
        entries.push((key_buf, key_str, value));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    out.push(b'M');
    out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for (key_buf, key_str, value) in entries {
        out.extend_from_slice(&key_buf);
        match (key_str, value.as_str()) {
            (Some("type"), Some(raw_type)) => {
                let normalized = raw_type.trim().to_ascii_lowercase();
                encode_str(out, &normalized);
            }
            (Some("port"), Some(raw_port)) => {
                if let Ok(port) = raw_port.trim().parse::<u16>() {
                    encode_u64(out, u64::from(port));
                } else {
                    encode_canonical_value(out, value);
                }
            }
            _ => encode_canonical_value(out, value),
        }
    }
}

fn encode_canonical_value(out: &mut Vec<u8>, value: &serde_yaml::Value) {
    match value {
        serde_yaml::Value::Null => out.push(b'N'),
        serde_yaml::Value::Bool(flag) => out.push(if *flag { b'T' } else { b'F' }),
        serde_yaml::Value::Number(number) => {
            if let Some(unsigned) = number.as_u64() {
                encode_u64(out, unsigned);
            } else if let Some(signed) = number.as_i64() {
                out.push(b'I');
                out.extend_from_slice(&signed.to_le_bytes());
            } else if let Some(float) = number.as_f64() {
                out.push(b'D');
                let bits = if float == 0.0 {
                    0.0_f64.to_bits()
                } else if float.is_nan() {
                    f64::NAN.to_bits()
                } else {
                    float.to_bits()
                };
                out.extend_from_slice(&bits.to_le_bytes());
            } else {
                let fallback = number.to_string();
                out.push(b'X');
                out.extend_from_slice(&(fallback.len() as u64).to_le_bytes());
                out.extend_from_slice(fallback.as_bytes());
            }
        }
        serde_yaml::Value::String(text) => encode_str(out, text),
        serde_yaml::Value::Sequence(items) => {
            out.push(b'L');
            out.extend_from_slice(&(items.len() as u64).to_le_bytes());
            for item in items {
                encode_canonical_value(out, item);
            }
        }
        serde_yaml::Value::Mapping(map) => {
            let mut entries: Vec<(Vec<u8>, &serde_yaml::Value)> = Vec::with_capacity(map.len());
            for (key, val) in map {
                let mut key_buf = Vec::new();
                encode_canonical_value(&mut key_buf, key);
                entries.push((key_buf, val));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            out.push(b'M');
            out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
            for (key_buf, val) in entries {
                out.extend_from_slice(&key_buf);
                encode_canonical_value(out, val);
            }
        }
        serde_yaml::Value::Tagged(tagged) => {
            out.push(b'G');
            let tag = tagged.tag.to_string();
            out.extend_from_slice(&(tag.len() as u64).to_le_bytes());
            out.extend_from_slice(tag.as_bytes());
            encode_canonical_value(out, &tagged.value);
        }
    }
}

fn extract_proxy_fingerprints(
    yaml: &str,
    label: &str,
    fingerprint_fn: &dyn Fn(&serde_yaml::Mapping) -> String,
) -> Result<BTreeMap<String, String>, AppError> {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    if cleaned.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let root: serde_yaml::Value = serde_yaml::from_str(cleaned).map_err(|error| {
        AppError::new(
            ErrorCode::ValidationFailed,
            format!("invalid {label} subscription YAML: {error}"),
        )
    })?;
    let map = match root {
        serde_yaml::Value::Null => return Ok(BTreeMap::new()),
        serde_yaml::Value::Mapping(map) => map,
        _ => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("{label} subscription YAML root must be a mapping"),
            ));
        }
    };
    let Some(proxies_value) = map.get("proxies") else {
        return Ok(BTreeMap::new());
    };
    let items = match proxies_value {
        serde_yaml::Value::Null => return Ok(BTreeMap::new()),
        serde_yaml::Value::Sequence(items) => items,
        _ => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("{label} subscription YAML `proxies` must be a sequence"),
            ));
        }
    };

    let mut extracted = BTreeMap::new();
    for item in items {
        let Some(proxy) = item.as_mapping() else {
            continue;
        };
        let Some(name) = proxy
            .get("name")
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        if extracted
            .insert(name.to_owned(), fingerprint_fn(proxy))
            .is_some()
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!("{label} subscription has duplicate proxy name '{name}'"),
            ));
        }
    }
    Ok(extracted)
}

/// Diff top-level `proxies:` between `previous_yaml` and `current_yaml` using
/// `fingerprint_fn` to compute each proxy's canonical content fingerprint.
///
/// A rename is emitted ONLY when a `content_fp` appears exactly once in
/// removed candidates and exactly once in added candidates after matching
/// unchanged names. Same-name parameter changes require a new identity.
pub fn diff_subscription_yamls(
    previous_yaml: &str,
    current_yaml: &str,
    fingerprint_fn: &dyn Fn(&serde_yaml::Mapping) -> String,
) -> Result<SubscriptionDiff, AppError> {
    let previous = extract_proxy_fingerprints(previous_yaml, "previous", fingerprint_fn)?;
    let current = extract_proxy_fingerprints(current_yaml, "current", fingerprint_fn)?;
    Ok(diff_proxy_fingerprints(&previous, &current))
}

fn diff_proxy_fingerprints(
    previous: &BTreeMap<String, String>,
    current: &BTreeMap<String, String>,
) -> SubscriptionDiff {
    let mut unchanged = Vec::new();
    let mut modified_same_name = Vec::new();
    let mut modified_name_fps = BTreeSet::new();
    let mut removed_by_fp: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut added_by_fp: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (name, prev_fp) in previous {
        if let Some(curr_fp) = current.get(name) {
            if prev_fp == curr_fp {
                unchanged.push(name.clone());
            } else {
                modified_same_name.push(name.clone());
                modified_name_fps.insert(prev_fp.clone());
                modified_name_fps.insert(curr_fp.clone());
            }
        } else {
            removed_by_fp
                .entry(prev_fp.clone())
                .or_default()
                .push(name.clone());
        }
    }

    for (name, curr_fp) in current {
        if !previous.contains_key(name) {
            added_by_fp
                .entry(curr_fp.clone())
                .or_default()
                .push(name.clone());
        }
    }

    let candidate_fps: BTreeSet<&str> = removed_by_fp
        .keys()
        .chain(added_by_fp.keys())
        .map(String::as_str)
        .collect();

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut renamed = Vec::new();
    let mut ambiguous_fingerprints = Vec::new();

    for fp in candidate_fps {
        let rem: &[String] = removed_by_fp.get(fp).map_or(&[], Vec::as_slice);
        let add: &[String] = added_by_fp.get(fp).map_or(&[], Vec::as_slice);

        if rem.len() == 1 && add.len() == 1 && !modified_name_fps.contains(fp) {
            renamed.push(RenamedProxy {
                old_name: rem[0].clone(),
                new_name: add[0].clone(),
                content_fp: fp.to_owned(),
            });
        } else {
            if (!rem.is_empty() && !add.is_empty()) || rem.len() > 1 || add.len() > 1 {
                ambiguous_fingerprints.push(fp.to_owned());
            }
            removed.extend(rem.iter().cloned());
            added.extend(add.iter().cloned());
        }
    }

    added.sort();
    removed.sort();
    renamed.sort_by(|a, b| {
        a.old_name
            .cmp(&b.old_name)
            .then_with(|| a.new_name.cmp(&b.new_name))
            .then_with(|| a.content_fp.cmp(&b.content_fp))
    });
    modified_same_name.sort();
    unchanged.sort();
    ambiguous_fingerprints.sort();

    SubscriptionDiff {
        added,
        removed,
        renamed,
        modified_same_name,
        unchanged,
        ambiguous_fingerprints,
    }
}

/// Reconcile a Remote/Local profile's `lock.json` `node_ids` (`proxy name -> 8-char hex ID`)
/// across import or refresh:
/// - Same name + same fingerprint (`unchanged`): preserve existing ID (if valid & collision-free).
/// - Unique 1-to-1 same-content rename (`renamed`): preserve existing ID under the new name.
/// - Parameter change with same name (`modified_same_name`): allocate a brand-new ID.
/// - Newly added or ambiguous fingerprint (`added`): allocate a brand-new ID.
/// - Avoids collisions with `external_used_ids`, already-assigned IDs, and retired IDs from
///   `previous_node_ids`.
pub fn reconcile_subscription_node_ids(
    previous_yaml: Option<&str>,
    previous_node_ids: Option<&BTreeMap<String, String>>,
    current_yaml: &str,
    fingerprint_fn: &dyn Fn(&serde_yaml::Mapping) -> String,
    external_used_ids: &HashSet<String>,
) -> Result<BTreeMap<String, String>, AppError> {
    let current = extract_proxy_fingerprints(current_yaml, "current", fingerprint_fn)?;
    if current.is_empty() {
        return Ok(BTreeMap::new());
    }

    let mut next_ids = BTreeMap::new();
    let mut assigned_ids: HashSet<String> = HashSet::with_capacity(current.len());
    let mut alloc_forbidden: HashSet<String> =
        HashSet::with_capacity(external_used_ids.len() + current.len());
    for id in external_used_ids {
        alloc_forbidden.insert(id.clone());
    }
    if let Some(prev_ids) = previous_node_ids {
        for id in prev_ids.values() {
            alloc_forbidden.insert(id.clone());
        }
    }

    if let (Some(prev_yaml), Some(prev_ids)) = (previous_yaml, previous_node_ids)
        && !prev_ids.is_empty()
        && let Ok(previous) = extract_proxy_fingerprints(prev_yaml, "previous", fingerprint_fn)
    {
        let diff = diff_proxy_fingerprints(&previous, &current);

        for name in &diff.unchanged {
            if let Some(old_id) = prev_ids.get(name)
                && is_valid_node_id(old_id)
                && !external_used_ids.contains(old_id)
                && assigned_ids.insert(old_id.clone())
            {
                next_ids.insert(name.clone(), old_id.clone());
            }
        }

        for renamed in &diff.renamed {
            if let Some(old_id) = prev_ids.get(&renamed.old_name)
                && is_valid_node_id(old_id)
                && !external_used_ids.contains(old_id)
                && assigned_ids.insert(old_id.clone())
            {
                next_ids.insert(renamed.new_name.clone(), old_id.clone());
            }
        }
    }

    for name in current.keys() {
        if !next_ids.contains_key(name) {
            let fresh_id = allocate_unique_node_id_from_set(&mut alloc_forbidden)?;
            assigned_ids.insert(fresh_id.clone());
            next_ids.insert(name.clone(), fresh_id);
        }
    }

    Ok(next_ids)
}

/// A deterministic selector group reselection derived from a unique 1-to-1 rename.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SelectorReselection {
    pub group: String,
    pub previous_selected: String,
    pub next_selected: String,
}

/// Compute `select` proxy-group reselections after a subscription refresh.
///
/// Only reselects when:
/// 1. The group still exists in `current_group_members`,
/// 2. `previous_selected` is no longer present in the group's current members,
/// 3. `diff.renamed` has a unique entry with `old_name == previous_selected`, and
/// 4. `entry.new_name` is present in the group's current members.
///
/// Returned items are ordered deterministically by `group`.
pub fn compute_selector_reselections(
    previous_selections: &BTreeMap<String, String>,
    current_group_members: &BTreeMap<String, Vec<String>>,
    diff: &SubscriptionDiff,
) -> Vec<SelectorReselection> {
    let mut unique_renames: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for entry in &diff.renamed {
        if entry.old_name == entry.new_name {
            continue;
        }
        unique_renames
            .entry(entry.old_name.as_str())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(entry.new_name.as_str()));
    }

    let mut reselections = Vec::new();
    for (group, old_selected) in previous_selections {
        let Some(members) = current_group_members.get(group) else {
            continue;
        };
        if members.iter().any(|member| member == old_selected) {
            continue;
        }
        let Some(new_name) = unique_renames.get(old_selected.as_str()).copied().flatten() else {
            continue;
        };
        if members.iter().any(|member| member.as_str() == new_name) {
            reselections.push(SelectorReselection {
                group: group.clone(),
                previous_selected: old_selected.clone(),
                next_selected: new_name.to_owned(),
            });
        }
    }

    reselections
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir().join(format!(
                "verge-lock-test-{label}-{}-{}",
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

    #[test]
    fn sha256_hex_matches_known_digest() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn profile_lock_round_trip_and_private_permissions() {
        let dir = TestDir::new("roundtrip");
        let path = dir.0.join("profiles/daily/lock.json");
        let lock = ProfileLock::for_source(b"proxies:\n  - name: HK\n", 1_766_900_123);

        save_profile_lock(&path, &lock).unwrap();
        let loaded = load_profile_lock(&path).unwrap();
        assert_eq!(loaded, Some(lock));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn load_profile_lock_returns_none_when_missing() {
        let dir = TestDir::new("missing");
        let path = dir.0.join("does-not-exist/lock.json");
        assert_eq!(load_profile_lock(&path).unwrap(), None);
    }

    #[test]
    fn profile_lock_rejects_invalid_version_unknown_fields_and_oversized_file() {
        let dir = TestDir::new("validation");

        let bad_version_path = dir.0.join("bad-version.json");
        fs::write(
            &bad_version_path,
            r#"{"version": 2, "source_sha256": "abcd", "refreshed_at": 100}"#,
        )
        .unwrap();
        let err = load_profile_lock(&bad_version_path).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);

        let unsaved_path = dir.0.join("unsaved.json");
        let invalid_lock = ProfileLock {
            version: 99,
            source_sha256: sha256_hex(b"yaml"),
            refreshed_at: 100,
            node_ids: BTreeMap::new(),
        };
        assert_eq!(
            save_profile_lock(&unsaved_path, &invalid_lock)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert!(!unsaved_path.exists());

        // Recognized v1 lock.json tolerantly ignores unknown extra fields.
        let unknown_field_path = dir.0.join("unknown-field.json");
        fs::write(
            &unknown_field_path,
            r#"{"version": 1, "source_sha256": "abcd", "refreshed_at": 100, "nodes": [], "extra_meta": true}"#,
        )
        .unwrap();
        let loaded = load_profile_lock(&unknown_field_path)
            .unwrap()
            .expect("v1 lock.json with unknown extra fields must load cleanly");
        assert_eq!(loaded.source_sha256, "abcd");
        assert_eq!(loaded.refreshed_at, 100);

        let oversized_path = dir.0.join("oversized.json");
        let oversized_payload = vec![b' '; PROFILE_LOCK_FILE_LIMIT + 1];
        fs::write(&oversized_path, oversized_payload).unwrap();
        assert_eq!(
            load_profile_lock(&oversized_path).unwrap_err().code,
            ErrorCode::StorageFailed
        );
    }

    #[test]
    fn default_proxy_content_fingerprint_normalizes_and_excludes_name_and_dialer() {
        let a: serde_yaml::Mapping = serde_yaml::from_str(
            r#"
name: "JP-01"
type: "SOCKS5"
server: "104.28.41.91"
port: "1080"
username: "u1"
password: "secret"
dialer-proxy: "Relay-A"
ws-opts:
  path: "/ws"
  headers:
    Host: "example.com"
    X-Test: "1"
"#,
        )
        .unwrap();

        let b: serde_yaml::Mapping = serde_yaml::from_str(
            r#"
ws-opts:
  headers:
    X-Test: "1"
    Host: "example.com"
  path: "/ws"
password: "secret"
username: "u1"
port: 1080
server: "104.28.41.91"
type: "socks5"
name: "JP-Tokyo-Renamed"
"#,
        )
        .unwrap();

        let c: serde_yaml::Mapping = serde_yaml::from_str(
            r#"
name: "JP-01"
type: "socks5"
server: "104.28.41.91"
port: 1080
username: "u1"
password: "rotated-secret"
"#,
        )
        .unwrap();

        let fp_a = default_proxy_content_fingerprint(&a);
        let fp_b = default_proxy_content_fingerprint(&b);
        let fp_c = default_proxy_content_fingerprint(&c);

        assert!(fp_a.starts_with("sha256:"));
        assert_eq!(fp_a, fp_b);
        assert_ne!(fp_a, fp_c);
    }

    #[test]
    fn diff_subscription_yamls_classifies_all_standard_transitions() {
        let previous = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "old-password"
  - name: "JP-Old"
    type: socks5
    server: 198.51.100.3
    port: 1080
    username: "jp"
    password: "jp-secret"
  - name: "SG-Gone"
    type: ss
    server: 198.51.100.4
    port: 8388
    cipher: aes-128-gcm
    password: "sg"
"#;

        let current = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "new-password"
  - password: "jp-secret"
    username: "jp"
    port: 1080
    server: 198.51.100.3
    type: SOCKS5
    dialer-proxy: "HK-Stay"
    name: "JP-New"
  - name: "TW-Added"
    type: ss
    server: 198.51.100.5
    port: 8388
    cipher: aes-128-gcm
    password: "tw"
"#;

        let diff =
            diff_subscription_yamls(previous, current, &default_proxy_content_fingerprint).unwrap();

        assert!(diff.has_changes());
        assert_eq!(diff.unchanged, vec!["HK-Stay"]);
        assert_eq!(diff.modified_same_name, vec!["US-Rotate"]);
        assert_eq!(diff.removed, vec!["SG-Gone"]);
        assert_eq!(diff.added, vec!["TW-Added"]);
        assert!(diff.ambiguous_fingerprints.is_empty());
        assert_eq!(diff.renamed.len(), 1);
        assert_eq!(diff.renamed[0].old_name, "JP-Old");
        assert_eq!(diff.renamed[0].new_name, "JP-New");
        assert!(diff.renamed[0].content_fp.starts_with("sha256:"));
    }

    #[test]
    fn diff_subscription_yamls_refuses_duplicate_and_ambiguous_fingerprints() {
        let previous = r#"
proxies:
  - name: "Dup-A"
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: "same"
  - name: "Dup-B"
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: "same"
  - name: "Keep-Orig"
    type: ss
    server: 203.0.113.20
    port: 8388
    cipher: aes-128-gcm
    password: "keep"
  - name: "Keep-Clone-Old"
    type: ss
    server: 203.0.113.20
    port: 8388
    cipher: aes-128-gcm
    password: "keep"
"#;

        let current = r#"
proxies:
  - name: "Dup-New-1"
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: "same"
  - name: "Dup-New-2"
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: "same"
  - name: "Keep-Orig"
    type: ss
    server: 203.0.113.20
    port: 8388
    cipher: aes-128-gcm
    password: "keep"
  - name: "Keep-Clone-New"
    type: ss
    server: 203.0.113.20
    port: 8388
    cipher: aes-128-gcm
    password: "keep"
"#;

        let diff =
            diff_subscription_yamls(previous, current, &default_proxy_content_fingerprint).unwrap();

        assert_eq!(diff.renamed.len(), 1);
        assert_eq!(diff.renamed[0].old_name, "Keep-Clone-Old");
        assert_eq!(diff.renamed[0].new_name, "Keep-Clone-New");
        assert_eq!(diff.unchanged, vec!["Keep-Orig"]);
        assert_eq!(diff.removed, vec!["Dup-A", "Dup-B"]);
        assert_eq!(diff.added, vec!["Dup-New-1", "Dup-New-2"]);
        assert_eq!(diff.ambiguous_fingerprints.len(), 1);
        let conflict = "proxies: [{name: A, port: 1}, {name: ' A ', port: 2}]";
        assert_eq!(
            diff_subscription_yamls(previous, conflict, &default_proxy_content_fingerprint)
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );

        // Also refuse renaming when the matching fingerprint appears in `modified_same_name`.
        let prev_mod = r#"
proxies:
  - name: "Mod-Node"
    type: ss
    server: 203.0.113.30
    port: 8388
    cipher: aes-128-gcm
    password: "v1"
  - name: "Removed-Alias"
    type: ss
    server: 203.0.113.30
    port: 8388
    cipher: aes-128-gcm
    password: "v2"
"#;
        let curr_mod = r#"
proxies:
  - name: "Mod-Node"
    type: ss
    server: 203.0.113.30
    port: 8388
    cipher: aes-128-gcm
    password: "v2"
  - name: "Added-Alias"
    type: ss
    server: 203.0.113.30
    port: 8388
    cipher: aes-128-gcm
    password: "v2"
"#;
        let mod_diff =
            diff_subscription_yamls(prev_mod, curr_mod, &default_proxy_content_fingerprint)
                .unwrap();
        assert_eq!(mod_diff.modified_same_name, vec!["Mod-Node"]);
        assert!(mod_diff.renamed.is_empty());
        assert_eq!(mod_diff.removed, vec!["Removed-Alias"]);
        assert_eq!(mod_diff.added, vec!["Added-Alias"]);
        assert_eq!(mod_diff.ambiguous_fingerprints.len(), 1);
    }

    #[test]
    fn diff_subscription_yamls_supports_injected_fingerprinter_and_skips_invalid_entries() {
        let previous = r#"
proxies:
  - "not-a-mapping"
  - type: ss
    server: 198.51.100.1
  - name: "   "
    type: ss
    server: 198.51.100.1
  - name: "Node-Old"
    tag: "fp-42"
"#;
        let current = r#"
proxies:
  - name: "Node-New"
    tag: "fp-42"
"#;

        let custom_fp = |proxy: &serde_yaml::Mapping| {
            proxy
                .get("tag")
                .and_then(serde_yaml::Value::as_str)
                .unwrap_or("missing")
                .to_owned()
        };

        let diff = diff_subscription_yamls(previous, current, &custom_fp).unwrap();
        assert_eq!(
            diff.renamed,
            vec![RenamedProxy {
                old_name: "Node-Old".to_owned(),
                new_name: "Node-New".to_owned(),
                content_fp: "fp-42".to_owned(),
            }]
        );
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());

        let empty_diff =
            diff_subscription_yamls("", "mixed-port: 7890\n", &default_proxy_content_fingerprint)
                .unwrap();
        assert!(!empty_diff.has_changes());

        let err = diff_subscription_yamls(
            "proxies: not-a-list\n",
            "",
            &default_proxy_content_fingerprint,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
    }

    #[test]
    fn compute_selector_reselections_handles_unique_renames_and_all_skip_conditions() {
        let diff = SubscriptionDiff {
            added: vec!["Dup-New-1".to_owned(), "Dup-New-2".to_owned()],
            removed: vec!["Dup-Old".to_owned()],
            renamed: vec![
                RenamedProxy {
                    old_name: "JP-Old".to_owned(),
                    new_name: "JP-New".to_owned(),
                    content_fp: "sha256:jp".to_owned(),
                },
                RenamedProxy {
                    old_name: "US-Old".to_owned(),
                    new_name: "US-New".to_owned(),
                    content_fp: "sha256:us".to_owned(),
                },
                RenamedProxy {
                    old_name: "Filtered-Old".to_owned(),
                    new_name: "Filtered-New".to_owned(),
                    content_fp: "sha256:filtered".to_owned(),
                },
            ],
            modified_same_name: Vec::new(),
            unchanged: vec!["HK-Stay".to_owned()],
            ambiguous_fingerprints: vec!["sha256:dup".to_owned()],
        };

        let previous_selections = BTreeMap::from([
            ("Streaming".to_owned(), "US-Old".to_owned()),
            ("Proxy".to_owned(), "JP-Old".to_owned()),
            ("StillPresent".to_owned(), "JP-Old".to_owned()),
            ("GoneGroup".to_owned(), "JP-Old".to_owned()),
            ("MissingNewMember".to_owned(), "Filtered-Old".to_owned()),
            ("AmbiguousGroup".to_owned(), "Dup-Old".to_owned()),
            ("UnchangedGroup".to_owned(), "HK-Stay".to_owned()),
        ]);

        let current_group_members = BTreeMap::from([
            (
                "Streaming".to_owned(),
                vec!["US-New".to_owned(), "DIRECT".to_owned()],
            ),
            (
                "Proxy".to_owned(),
                vec!["HK-Stay".to_owned(), "JP-New".to_owned()],
            ),
            (
                "StillPresent".to_owned(),
                vec!["JP-Old".to_owned(), "JP-New".to_owned()],
            ),
            ("MissingNewMember".to_owned(), vec!["HK-Stay".to_owned()]),
            (
                "AmbiguousGroup".to_owned(),
                vec!["Dup-New-1".to_owned(), "Dup-New-2".to_owned()],
            ),
            ("UnchangedGroup".to_owned(), vec!["HK-Stay".to_owned()]),
        ]);

        let reselections =
            compute_selector_reselections(&previous_selections, &current_group_members, &diff);

        assert_eq!(
            reselections,
            vec![
                SelectorReselection {
                    group: "Proxy".to_owned(),
                    previous_selected: "JP-Old".to_owned(),
                    next_selected: "JP-New".to_owned(),
                },
                SelectorReselection {
                    group: "Streaming".to_owned(),
                    previous_selected: "US-Old".to_owned(),
                    next_selected: "US-New".to_owned(),
                },
            ]
        );

        // Defensively refuse duplicate `old_name` entries in a hand-constructed diff.
        let dup_diff = SubscriptionDiff {
            renamed: vec![
                RenamedProxy {
                    old_name: "JP-Old".to_owned(),
                    new_name: "JP-New-A".to_owned(),
                    content_fp: "sha256:a".to_owned(),
                },
                RenamedProxy {
                    old_name: "JP-Old".to_owned(),
                    new_name: "JP-New-B".to_owned(),
                    content_fp: "sha256:b".to_owned(),
                },
            ],
            ..SubscriptionDiff::default()
        };
        let dup_selections = BTreeMap::from([("Proxy".to_owned(), "JP-Old".to_owned())]);
        let dup_members = BTreeMap::from([(
            "Proxy".to_owned(),
            vec!["JP-New-A".to_owned(), "JP-New-B".to_owned()],
        )]);
        assert!(compute_selector_reselections(&dup_selections, &dup_members, &dup_diff).is_empty());
    }

    #[test]
    fn profile_lock_persists_compact_node_ids_above_16kib_and_validates_entries() {
        let dir = TestDir::new("node-ids-large");
        let path = dir.0.join("profiles/large/lock.json");

        let mut node_ids = BTreeMap::new();
        for i in 0..800u32 {
            node_ids.insert(format!("Node-Long-Display-Name-{i:04}"), format!("{i:08x}"));
        }
        let lock = ProfileLock::for_source_with_node_ids(b"proxies: []\n", 1_766_900_999, node_ids);
        save_profile_lock(&path, &lock).unwrap();
        let raw_bytes = fs::read(&path).unwrap();
        assert!(raw_bytes.len() > 16 * 1024);
        assert!(!raw_bytes.contains(&b'\n'));
        assert_eq!(load_profile_lock(&path).unwrap(), Some(lock));

        let bad_id_lock = ProfileLock::for_source_with_node_ids(
            b"yaml",
            1,
            BTreeMap::from([("HK".to_owned(), "nd_12345".to_owned())]),
        );
        assert_eq!(
            save_profile_lock(&dir.0.join("bad-id.json"), &bad_id_lock)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );

        let dup_id_lock = ProfileLock::for_source_with_node_ids(
            b"yaml",
            1,
            BTreeMap::from([
                ("HK-1".to_owned(), "a1b2c3d4".to_owned()),
                ("HK-2".to_owned(), "a1b2c3d4".to_owned()),
            ]),
        );
        assert_eq!(
            save_profile_lock(&dir.0.join("dup-id.json"), &dup_id_lock)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }

    #[test]
    fn reconcile_subscription_node_ids_handles_continuity_changes_ambiguity_and_collisions() {
        let v1 = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "old-password"
  - name: "JP-Old"
    type: socks5
    server: 198.51.100.3
    port: 1080
    username: "jp"
    password: "jp-secret"
  - name: "Dup-A"
    type: ss
    server: 198.51.100.4
    port: 8388
    cipher: aes-128-gcm
    password: "dup"
  - name: "Dup-B"
    type: ss
    server: 198.51.100.4
    port: 8388
    cipher: aes-128-gcm
    password: "dup"
"#;
        let v2 = r#"
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "new-password"
  - name: "JP-New"
    type: SOCKS5
    server: 198.51.100.3
    port: "1080"
    username: "jp"
    password: "jp-secret"
    dialer-proxy: "HK-Stay"
  - name: "Dup-A"
    type: ss
    server: 198.51.100.4
    port: 8388
    cipher: aes-128-gcm
    password: "dup"
  - name: "Dup-B-Renamed"
    type: ss
    server: 198.51.100.4
    port: 8388
    cipher: aes-128-gcm
    password: "dup"
  - name: "TW-Added"
    type: ss
    server: 198.51.100.5
    port: 8388
    cipher: aes-128-gcm
    password: "tw"
"#;

        let external = HashSet::from(["deadbeef".to_owned()]);
        let ids_v1 = reconcile_subscription_node_ids(
            None,
            None,
            v1,
            &default_proxy_content_fingerprint,
            &external,
        )
        .unwrap();
        assert_eq!(ids_v1.len(), 5);
        for id in ids_v1.values() {
            assert!(is_valid_node_id(id));
            assert_ne!(id, "deadbeef");
        }
        assert_eq!(ids_v1.values().collect::<HashSet<_>>().len(), 5);

        let ids_v2 = reconcile_subscription_node_ids(
            Some(v1),
            Some(&ids_v1),
            v2,
            &default_proxy_content_fingerprint,
            &external,
        )
        .unwrap();
        assert_eq!(ids_v2.len(), 6);
        // Same name + same fp -> keep ID (including Dup-A whose fp is shared).
        assert_eq!(ids_v2["HK-Stay"], ids_v1["HK-Stay"]);
        assert_eq!(ids_v2["Dup-A"], ids_v1["Dup-A"]);
        // Unique 1-to-1 same-content rename -> carry over ID.
        assert_eq!(ids_v2["JP-New"], ids_v1["JP-Old"]);
        // Parameter change with same name -> brand-new ID.
        assert_ne!(ids_v2["US-Rotate"], ids_v1["US-Rotate"]);
        // Once Dup-A is matched, only one rename remains.
        assert_eq!(ids_v2["Dup-B-Renamed"], ids_v1["Dup-B"]);
        // All IDs valid, unique, and collision-free.
        assert_eq!(ids_v2.values().collect::<HashSet<_>>().len(), 6);
        for id in ids_v2.values() {
            assert!(is_valid_node_id(id));
            assert!(!external.contains(id));
        }

        // External collision on a previously carried ID forces reallocation.
        let colliding_external = HashSet::from([ids_v2["HK-Stay"].clone()]);
        let ids_v3 = reconcile_subscription_node_ids(
            Some(v2),
            Some(&ids_v2),
            v2,
            &default_proxy_content_fingerprint,
            &colliding_external,
        )
        .unwrap();
        assert_ne!(ids_v3["HK-Stay"], ids_v2["HK-Stay"]);
        assert_eq!(ids_v3["JP-New"], ids_v2["JP-New"]);
    }
}
