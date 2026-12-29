//! Permanent per-node exit IP/ASN telemetry store (`profiles/node-telemetry.json`).
//!
//! Entries are retained permanently (no TTL expiry): re-probing a node overwrites
//! its cached observation for `(node_ref, chain_fingerprint)`. Within the same
//! `node_revision`, IPv4 and IPv6 observations are updated independently so a
//! single-family failure never clobbers a previously valid observation for the
//! other address family. Capacity is bounded by [`MAX_TELEMETRY_ENTRIES`],
//! evicting the oldest `probed_at` entries when full.

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{DataPaths, atomic_write_private, read_bounded, storage_error};
use crate::domain::{AppError, ErrorCode};

pub const NODE_TELEMETRY_VERSION: u32 = 1;
pub const MAX_TELEMETRY_ENTRIES: usize = 1000;
pub const MAX_TELEMETRY_FILE_BYTES: usize = 4 * 1024 * 1024;

const MAX_NODE_REF_BYTES: usize = 512;
const MAX_REVISION_BYTES: usize = 256;
const MAX_CHAIN_FP_BYTES: usize = 256;
const MAX_FIELD_BYTES: usize = 256;

/// Composite lookup key for a cached telemetry entry.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct NodeTelemetryKey {
    pub node_ref: String,
    pub chain_fingerprint: String,
}

/// Exit IP/ASN observation for a single IP address family (IPv4 or IPv6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IpFamilyObservation {
    pub ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_type: Option<String>,
    pub probed_at: i64,
    pub provider_id: String,
}

/// Permanent cached telemetry record keyed by `(node_ref, chain_fingerprint)`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeTelemetryEntry {
    pub node_ref: String,
    pub node_revision: String,
    pub chain_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<IpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<IpFamilyObservation>,
    pub probed_at: i64,
}

impl NodeTelemetryEntry {
    pub fn key(&self) -> NodeTelemetryKey {
        NodeTelemetryKey {
            node_ref: self.node_ref.clone(),
            chain_fingerprint: self.chain_fingerprint.clone(),
        }
    }

    /// Returns `true` when the cached entry was recorded against a different
    /// node `content_fp` than `current_revision`.
    pub fn is_revision_stale(&self, current_revision: &str) -> bool {
        self.node_revision != current_revision
    }
}

/// On-disk JSON schema for `profiles/node-telemetry.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeTelemetryFile {
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<NodeTelemetryEntry>,
}

impl Default for NodeTelemetryFile {
    fn default() -> Self {
        Self {
            version: NODE_TELEMETRY_VERSION,
            entries: Vec::new(),
        }
    }
}

/// Daemon-owned persistent store for `profiles/node-telemetry.json`.
#[derive(Clone, Debug)]
pub struct NodeTelemetryStore {
    dir: PathBuf,
    path: PathBuf,
    file: NodeTelemetryFile,
}

impl NodeTelemetryStore {
    /// Open `profiles/node-telemetry.json` under `paths`. If the file does not
    /// exist yet, returns an empty in-memory store without writing to disk.
    pub fn open(paths: &DataPaths) -> Result<Self, AppError> {
        Self::open_at(paths.node_telemetry_file())
    }

    /// Open a telemetry store at an explicit file path.
    pub fn open_at(path: impl Into<PathBuf>) -> Result<Self, AppError> {
        let path = path.into();
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(PathBuf::new);
        let bytes = match read_bounded(&path, MAX_TELEMETRY_FILE_BYTES) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    dir,
                    path,
                    file: NodeTelemetryFile::default(),
                });
            }
            Err(error) => return Err(storage_error(error)),
        };

        let mut parsed: NodeTelemetryFile =
            serde_json::from_slice(&bytes).map_err(storage_error)?;
        validate_and_normalize_loaded_file(&mut parsed)?;
        Ok(Self {
            dir,
            path,
            file: parsed,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries(&self) -> &[NodeTelemetryEntry] {
        &self.file.entries
    }

    pub fn len(&self) -> usize {
        self.file.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.file.entries.is_empty()
    }

    pub fn snapshot_file(&self) -> NodeTelemetryFile {
        self.file.clone()
    }

    pub(crate) fn rebind_paths(&mut self, paths: &DataPaths) {
        self.dir = paths.profiles_dir();
        self.path = paths.node_telemetry_file();
    }

    /// Lookup a permanent telemetry entry by `(node_ref, chain_fingerprint)`.
    pub fn get(&self, node_ref: &str, chain_fingerprint: &str) -> Option<&NodeTelemetryEntry> {
        self.file.entries.iter().find(|entry| {
            entry.node_ref == node_ref && entry.chain_fingerprint == chain_fingerprint
        })
    }

    /// Return the most recently probed telemetry entry for `node_ref` across all
    /// chain fingerprints.
    pub fn latest_for_node(&self, node_ref: &str) -> Option<&NodeTelemetryEntry> {
        self.file
            .entries
            .iter()
            .filter(|entry| entry.node_ref == node_ref)
            .max_by(|left, right| {
                left.probed_at
                    .cmp(&right.probed_at)
                    .then_with(|| left.chain_fingerprint.cmp(&right.chain_fingerprint))
            })
    }

    /// List all cached chain entries for `node_ref`, newest `probed_at` first.
    pub fn list_for_node(&self, node_ref: &str) -> Vec<&NodeTelemetryEntry> {
        let mut matches: Vec<&NodeTelemetryEntry> = self
            .file
            .entries
            .iter()
            .filter(|entry| entry.node_ref == node_ref)
            .collect();
        matches.sort_by(|left, right| {
            right
                .probed_at
                .cmp(&left.probed_at)
                .then_with(|| left.chain_fingerprint.cmp(&right.chain_fingerprint))
        });
        matches
    }

    /// Record fresh IPv4 and/or IPv6 probe observations for `(node_ref, chain_fingerprint)`.
    ///
    /// - Permanent retention: entries never expire by TTL.
    /// - Same `node_revision`: preserves the other IP family's cached observation
    ///   when only one family succeeded, while overwriting whichever family was
    ///   freshly probed.
    /// - Changed `node_revision`: replaces the entry cleanly with the new revision's
    ///   fresh observations.
    /// - Capacity cap: evicts oldest `probed_at` entries only when exceeding
    ///   [`MAX_TELEMETRY_ENTRIES`].
    pub fn record_observation(
        &mut self,
        node_ref: &str,
        node_revision: &str,
        chain_fingerprint: &str,
        ipv4: Option<IpFamilyObservation>,
        ipv6: Option<IpFamilyObservation>,
        now: i64,
    ) -> Result<NodeTelemetryEntry, AppError> {
        let entry = NodeTelemetryEntry {
            node_ref: node_ref.to_owned(),
            node_revision: node_revision.to_owned(),
            chain_fingerprint: chain_fingerprint.to_owned(),
            ipv4,
            ipv6,
            probed_at: now,
        };
        self.record_observations_batch(vec![entry])?;
        self.get(node_ref.trim(), chain_fingerprint.trim())
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "observation older than retained telemetry",
                )
            })
    }

    pub fn record_observations_batch(
        &mut self,
        observations: Vec<NodeTelemetryEntry>,
    ) -> Result<Vec<bool>, AppError> {
        if observations.is_empty() {
            return Ok(Vec::new());
        }
        let mut next = self.file.clone();
        let mut applied = Vec::with_capacity(observations.len());
        for observation in observations {
            let started_at = observation.probed_at;
            let mut entry = normalize_entry(observation)?;
            let existing = next.entries.iter_mut().find(|old| {
                old.node_ref == entry.node_ref && old.chain_fingerprint == entry.chain_fingerprint
            });
            if let Some(old) = existing {
                if old.probed_at >= started_at {
                    applied.push(None);
                    continue;
                }
                if old.node_revision == entry.node_revision {
                    entry.ipv4 = entry.ipv4.or_else(|| old.ipv4.take());
                    entry.ipv6 = entry.ipv6.or_else(|| old.ipv6.take());
                }
                *old = entry;
                applied.push(Some((old.key(), old.probed_at)));
            } else {
                applied.push(Some((entry.key(), entry.probed_at)));
                next.entries.push(entry);
            }
        }
        evict_oldest_entries(&mut next.entries, MAX_TELEMETRY_ENTRIES);
        if next != self.file {
            self.persist_file(&next)?;
            self.file = next;
        }
        Ok(applied
            .into_iter()
            .map(|item| {
                item.is_some_and(|(key, timestamp)| {
                    self.get(&key.node_ref, &key.chain_fingerprint)
                        .is_some_and(|entry| entry.probed_at == timestamp)
                })
            })
            .collect())
    }

    /// Remove all telemetry entries for `node_ref` (across every chain fingerprint).
    /// Returns the number of removed entries.
    pub fn remove_node(&mut self, node_ref: &str) -> Result<usize, AppError> {
        let mut next = self.file.clone();
        let before = next.entries.len();
        next.entries.retain(|entry| entry.node_ref != node_ref);
        let removed = before - next.entries.len();
        if removed == 0 {
            return Ok(0);
        }
        self.persist_file(&next)?;
        self.file = next;
        Ok(removed)
    }

    /// Remove a single telemetry entry for `(node_ref, chain_fingerprint)`.
    pub fn remove_entry(
        &mut self,
        node_ref: &str,
        chain_fingerprint: &str,
    ) -> Result<bool, AppError> {
        let mut next = self.file.clone();
        let before = next.entries.len();
        next.entries.retain(|entry| {
            !(entry.node_ref == node_ref && entry.chain_fingerprint == chain_fingerprint)
        });
        if next.entries.len() == before {
            return Ok(false);
        }
        self.persist_file(&next)?;
        self.file = next;
        Ok(true)
    }

    /// Clear all telemetry entries and persist the empty store.
    pub fn clear(&mut self) -> Result<(), AppError> {
        if self.file.entries.is_empty() && !self.path.exists() {
            return Ok(());
        }
        let next = NodeTelemetryFile::default();
        self.persist_file(&next)?;
        self.file = next;
        Ok(())
    }

    fn persist_file(&self, file: &NodeTelemetryFile) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(file).map_err(storage_error)?;
        if bytes.len() > MAX_TELEMETRY_FILE_BYTES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "node-telemetry.json exceeds {} byte storage limit ({} bytes)",
                    MAX_TELEMETRY_FILE_BYTES,
                    bytes.len()
                ),
            ));
        }
        if !self.dir.as_os_str().is_empty() {
            DataPaths::ensure_private_dir(&self.dir).map_err(storage_error)?;
        }
        atomic_write_private(&self.path, &bytes).map_err(storage_error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IpFamily {
    V4,
    V6,
}

fn normalize_entry(mut entry: NodeTelemetryEntry) -> Result<NodeTelemetryEntry, AppError> {
    entry.node_ref = validate_required_token(&entry.node_ref, "node_ref", MAX_NODE_REF_BYTES)?;
    entry.node_revision =
        validate_required_token(&entry.node_revision, "node_revision", MAX_REVISION_BYTES)?;
    entry.chain_fingerprint = validate_required_token(
        &entry.chain_fingerprint,
        "chain_fingerprint",
        MAX_CHAIN_FP_BYTES,
    )?;
    entry.ipv4 = entry
        .ipv4
        .map(|obs| normalize_observation(obs, IpFamily::V4))
        .transpose()?;
    entry.ipv6 = entry
        .ipv6
        .map(|obs| normalize_observation(obs, IpFamily::V6))
        .transpose()?;
    entry.probed_at =
        latest_probe_timestamp(entry.probed_at, entry.ipv4.as_ref(), entry.ipv6.as_ref());
    Ok(entry)
}

fn latest_probe_timestamp(
    now: i64,
    ipv4: Option<&IpFamilyObservation>,
    ipv6: Option<&IpFamilyObservation>,
) -> i64 {
    let mut latest = now;
    if let Some(obs) = ipv4 {
        latest = latest.max(obs.probed_at);
    }
    if let Some(obs) = ipv6 {
        latest = latest.max(obs.probed_at);
    }
    latest
}

fn evict_oldest_entries(entries: &mut Vec<NodeTelemetryEntry>, max_entries: usize) {
    if entries.len() <= max_entries {
        return;
    }
    let remove_count = entries.len() - max_entries;
    let mut order: Vec<(i64, usize)> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry.probed_at, index))
        .collect();
    order.sort_unstable();

    let mut drop_flags = vec![false; entries.len()];
    for &(_, index) in order.iter().take(remove_count) {
        drop_flags[index] = true;
    }

    let mut index = 0usize;
    entries.retain(|_| {
        let keep = !drop_flags[index];
        index += 1;
        keep
    });
}

fn validate_and_normalize_loaded_file(file: &mut NodeTelemetryFile) -> Result<(), AppError> {
    if file.version != NODE_TELEMETRY_VERSION {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "unsupported node-telemetry.json version {} (expected {NODE_TELEMETRY_VERSION})",
                file.version
            ),
        ));
    }

    let mut deduped: Vec<NodeTelemetryEntry> = Vec::with_capacity(file.entries.len());
    let mut index_by_key: HashMap<NodeTelemetryKey, usize> = HashMap::new();

    for raw in file.entries.drain(..) {
        let normalized = normalize_entry(raw)
            .map_err(|err| AppError::new(ErrorCode::StorageFailed, err.message))?;
        let key = normalized.key();
        if let Some(&existing_idx) = index_by_key.get(&key) {
            if normalized.probed_at >= deduped[existing_idx].probed_at {
                deduped[existing_idx] = normalized;
            }
        } else {
            index_by_key.insert(key, deduped.len());
            deduped.push(normalized);
        }
    }

    evict_oldest_entries(&mut deduped, MAX_TELEMETRY_ENTRIES);
    file.entries = deduped;
    Ok(())
}

fn validate_required_token(raw: &str, field: &str, max_bytes: usize) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > max_bytes || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "{field} must be a non-empty string within {max_bytes} bytes without control characters"
            ),
        ));
    }
    Ok(trimmed.to_owned())
}

fn normalize_optional_field(raw: Option<String>, field: &str) -> Result<Option<String>, AppError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_FIELD_BYTES || trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("{field} must be within {MAX_FIELD_BYTES} bytes without control characters"),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

fn normalize_observation(
    obs: IpFamilyObservation,
    family: IpFamily,
) -> Result<IpFamilyObservation, AppError> {
    let ip = obs.ip.trim();
    let ip_valid = match family {
        IpFamily::V4 => ip.parse::<Ipv4Addr>().is_ok(),
        IpFamily::V6 => ip.parse::<Ipv6Addr>().is_ok(),
    };
    if !ip_valid {
        let label = match family {
            IpFamily::V4 => "IPv4",
            IpFamily::V6 => "IPv6",
        };
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("observation ip must be a valid {label} address"),
        ));
    }

    let provider_id = validate_required_token(&obs.provider_id, "provider_id", MAX_FIELD_BYTES)?;
    let country = normalize_optional_field(obs.country, "country")?;
    let country_code =
        normalize_optional_field(obs.country_code, "country_code")?.map(|c| c.to_ascii_uppercase());
    let region = normalize_optional_field(obs.region, "region")?;
    let city = normalize_optional_field(obs.city, "city")?;
    let asn = normalize_optional_field(obs.asn, "asn")?;
    let org = normalize_optional_field(obs.org, "org")?;
    let ip_type = normalize_optional_field(obs.ip_type, "ip_type")?;

    Ok(IpFamilyObservation {
        ip: ip.to_owned(),
        country,
        country_code,
        region,
        city,
        asn,
        org,
        ip_type,
        probed_at: obs.probed_at,
        provider_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_data_paths(tag: &str) -> DataPaths {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!(
            "verge-telemetry-{tag}-{}-{suffix}",
            std::process::id()
        ));
        DataPaths::new(root)
    }

    fn make_v4(ip: &str, ip_type: Option<&str>, probed_at: i64) -> IpFamilyObservation {
        IpFamilyObservation {
            ip: ip.to_owned(),
            country: Some("United States".to_owned()),
            country_code: Some("US".to_owned()),
            region: Some("California".to_owned()),
            city: Some("San Jose".to_owned()),
            asn: Some("AS7922".to_owned()),
            org: Some("Comcast Cable Communications".to_owned()),
            ip_type: ip_type.map(str::to_owned),
            probed_at,
            provider_id: "ipinfo".to_owned(),
        }
    }

    fn make_v6(ip: &str, ip_type: Option<&str>, probed_at: i64) -> IpFamilyObservation {
        IpFamilyObservation {
            ip: ip.to_owned(),
            country: Some("United States".to_owned()),
            country_code: Some("US".to_owned()),
            region: Some("California".to_owned()),
            city: Some("San Jose".to_owned()),
            asn: Some("AS7922".to_owned()),
            org: Some("Comcast Cable Communications".to_owned()),
            ip_type: ip_type.map(str::to_owned),
            probed_at,
            provider_id: "ipinfo".to_owned(),
        }
    }

    #[test]
    fn persists_permanently_with_private_permissions_and_never_expires_by_ttl() {
        let paths = temp_data_paths("permanent");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();
        assert!(store.is_empty());
        assert!(!paths.node_telemetry_file().exists());

        // Record an observation with an ancient timestamp (1970-01-01 + 1s).
        // Because telemetry is permanent (no 24h TTL), it must persist and reload intact.
        let ancient_ts = 1;
        let saved = store
            .record_observation(
                "manual:nd_alpha",
                "sha256:rev1",
                "direct",
                Some(make_v4("104.28.41.91", Some("residential"), ancient_ts)),
                None,
                ancient_ts,
            )
            .unwrap();
        assert_eq!(saved.probed_at, ancient_ts);
        assert_eq!(
            saved.ipv4.as_ref().and_then(|o| o.ip_type.as_deref()),
            Some("residential")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = fs::metadata(paths.node_telemetry_file())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
            let dir_mode = fs::metadata(paths.profiles_dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
        }

        let reloaded = NodeTelemetryStore::open(&paths).unwrap();
        assert_eq!(reloaded.len(), 1);
        let entry = reloaded.get("manual:nd_alpha", "direct").unwrap();
        assert_eq!(entry.probed_at, ancient_ts);
        assert_eq!(entry.ipv4.as_ref().unwrap().ip, "104.28.41.91");
        assert!(!entry.is_revision_stale("sha256:rev1"));
        assert!(entry.is_revision_stale("sha256:rev2"));

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn re_probing_overwrites_same_family_and_preserves_other_family_on_partial_failure() {
        let paths = temp_data_paths("independent-families");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();

        // 1. Initial probe succeeds for IPv4 only.
        store
            .record_observation(
                "manual:nd_home",
                "sha256:rev1",
                "direct",
                Some(make_v4("203.0.113.10", Some("residential"), 1000)),
                None,
                1000,
            )
            .unwrap();

        // 2. Subsequent probe succeeds for IPv6 while IPv4 fails (None):
        //    existing IPv4 MUST be preserved!
        let merged = store
            .record_observation(
                "manual:nd_home",
                "sha256:rev1",
                "direct",
                None,
                Some(make_v6("2001:db8::10", Some("residential"), 2000)),
                2000,
            )
            .unwrap();
        assert_eq!(merged.ipv4.as_ref().unwrap().ip, "203.0.113.10");
        assert_eq!(merged.ipv4.as_ref().unwrap().probed_at, 1000);
        assert_eq!(merged.ipv6.as_ref().unwrap().ip, "2001:db8::10");
        assert_eq!(merged.ipv6.as_ref().unwrap().probed_at, 2000);
        assert_eq!(merged.probed_at, 2000);

        // 3. Re-probe IPv4 only (IPv6 fails / None):
        //    IPv4 is overwritten with new IP while existing IPv6 is preserved!
        let overwritten = store
            .record_observation(
                "manual:nd_home",
                "sha256:rev1",
                "direct",
                Some(make_v4("198.51.100.77", Some("isp"), 3000)),
                None,
                3000,
            )
            .unwrap();
        assert_eq!(overwritten.ipv4.as_ref().unwrap().ip, "198.51.100.77");
        assert_eq!(
            overwritten.ipv4.as_ref().unwrap().ip_type.as_deref(),
            Some("isp")
        );
        assert_eq!(overwritten.ipv4.as_ref().unwrap().probed_at, 3000);
        assert_eq!(overwritten.ipv6.as_ref().unwrap().ip, "2001:db8::10");
        assert_eq!(overwritten.probed_at, 3000);
        assert_eq!(store.len(), 1);

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn batch_is_atomic_and_ignores_older_and_equal_probes() {
        let paths = temp_data_paths("batch");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();
        let fresh = store
            .record_observation(
                "manual:home",
                "v2",
                "direct",
                Some(make_v4("203.0.113.1", None, 200)),
                None,
                200,
            )
            .unwrap();
        let mut late = fresh.clone();
        late.node_revision = "v1".into();
        late.probed_at = 100;
        let mut tied = late.clone();
        tied.probed_at = 200;
        let mut other = fresh.clone();
        other.node_ref = "manual:other".into();
        let mut invalid = other.clone();
        invalid.node_ref.clear();
        assert!(
            store
                .record_observations_batch(vec![other.clone(), invalid])
                .is_err()
        );
        assert_eq!(NodeTelemetryStore::open(&paths).unwrap().len(), 1);
        assert_eq!(store.len(), 1);
        assert_eq!(
            store
                .record_observations_batch(vec![late, tied, other.clone()])
                .unwrap(),
            [false, false, true]
        );
        let reopened = NodeTelemetryStore::open(&paths).unwrap();
        assert_eq!(reopened.entries(), &[fresh, other]);
        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn revision_change_replaces_stale_entry_cleanly_without_carrying_over_old_families() {
        let paths = temp_data_paths("revision-replace");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();

        store
            .record_observation(
                "manual:nd_rot",
                "sha256:old-creds",
                "sha256:chain-jp",
                Some(make_v4("203.0.113.1", Some("residential"), 1000)),
                Some(make_v6("2001:db8::1", Some("residential"), 1000)),
                1000,
            )
            .unwrap();

        // User rotates proxy credentials -> new node_revision; only IPv4 succeeds.
        // Old IPv6 from previous revision MUST NOT bleed into the new revision!
        let replaced = store
            .record_observation(
                "manual:nd_rot",
                "sha256:new-creds",
                "sha256:chain-jp",
                Some(make_v4("198.51.100.99", Some("datacenter"), 5000)),
                None,
                5000,
            )
            .unwrap();
        assert_eq!(replaced.node_revision, "sha256:new-creds");
        assert_eq!(replaced.ipv4.as_ref().unwrap().ip, "198.51.100.99");
        assert_eq!(replaced.ipv6, None);
        assert_eq!(replaced.probed_at, 5000);
        assert_eq!(store.len(), 1);

        let reloaded = NodeTelemetryStore::open(&paths).unwrap();
        let entry = reloaded.get("manual:nd_rot", "sha256:chain-jp").unwrap();
        assert_eq!(entry, &replaced);

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn lookup_helpers_and_remove_and_clear_work_across_chains() {
        let paths = temp_data_paths("lookup-remove");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();

        store
            .record_observation(
                "sub:airport:HK-01",
                "sha256:r1",
                "direct",
                Some(make_v4("203.0.113.1", None, 100)),
                None,
                100,
            )
            .unwrap();
        store
            .record_observation(
                "sub:airport:HK-01",
                "sha256:r1",
                "sha256:via-jp",
                Some(make_v4("203.0.113.2", Some("hosting"), 500)),
                None,
                500,
            )
            .unwrap();
        store
            .record_observation(
                "manual:nd_keep",
                "sha256:r2",
                "direct",
                Some(make_v4("198.51.100.5", Some("isp"), 300)),
                None,
                300,
            )
            .unwrap();

        let latest = store.latest_for_node("sub:airport:HK-01").unwrap();
        assert_eq!(latest.chain_fingerprint, "sha256:via-jp");
        assert_eq!(latest.probed_at, 500);
        assert_eq!(store.list_for_node("sub:airport:HK-01").len(), 2);

        let removed = store.remove_node("sub:airport:HK-01").unwrap();
        assert_eq!(removed, 2);
        assert!(store.latest_for_node("sub:airport:HK-01").is_none());
        assert_eq!(store.len(), 1);
        assert!(store.get("manual:nd_keep", "direct").is_some());

        // Removing a non-existent node is a no-op.
        assert_eq!(store.remove_node("manual:nd_missing").unwrap(), 0);

        store.clear().unwrap();
        assert!(store.is_empty());
        let reloaded = NodeTelemetryStore::open(&paths).unwrap();
        assert!(reloaded.is_empty());

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn evicts_oldest_probed_at_entries_when_exceeding_max_capacity() {
        let paths = temp_data_paths("eviction");
        DataPaths::ensure_private_dir(&paths.profiles_dir()).unwrap();

        // Pre-seed MAX_TELEMETRY_ENTRIES entries with non-monotonic timestamps so
        // eviction is proven to select strictly by oldest `probed_at`, not insertion order.
        let mut seed_entries = Vec::with_capacity(MAX_TELEMETRY_ENTRIES);
        for index in 0..MAX_TELEMETRY_ENTRIES {
            let probed_at = if index == 42 {
                10 // oldest
            } else if index == 500 {
                20 // second oldest
            } else if index == 999 {
                30 // third oldest
            } else {
                1_000 + index as i64
            };
            seed_entries.push(NodeTelemetryEntry {
                node_ref: format!("manual:nd_{index:04}"),
                node_revision: "sha256:rev".to_owned(),
                chain_fingerprint: "direct".to_owned(),
                ipv4: Some(make_v4("203.0.113.1", None, probed_at)),
                ipv6: None,
                probed_at,
            });
        }
        let seed_file = NodeTelemetryFile {
            version: NODE_TELEMETRY_VERSION,
            entries: seed_entries,
        };
        atomic_write_private(
            &paths.node_telemetry_file(),
            &serde_json::to_vec(&seed_file).unwrap(),
        )
        .unwrap();

        let mut store = NodeTelemetryStore::open(&paths).unwrap();
        assert_eq!(store.len(), MAX_TELEMETRY_ENTRIES);

        // Inserting 3 new entries must evict indices 42 (ts=10), 500 (ts=20), 999 (ts=30).
        for extra in 0..3 {
            let ts = 10_000 + extra;
            store
                .record_observation(
                    &format!("manual:nd_new_{extra}"),
                    "sha256:rev",
                    "direct",
                    Some(make_v4("198.51.100.1", Some("residential"), ts)),
                    None,
                    ts,
                )
                .unwrap();
            assert_eq!(store.len(), MAX_TELEMETRY_ENTRIES);
        }

        assert!(store.get("manual:nd_0042", "direct").is_none());
        assert!(store.get("manual:nd_0500", "direct").is_none());
        assert!(store.get("manual:nd_0999", "direct").is_none());
        assert!(store.get("manual:nd_0000", "direct").is_some());
        assert!(store.get("manual:nd_new_0", "direct").is_some());
        assert!(store.get("manual:nd_new_2", "direct").is_some());

        let reloaded = NodeTelemetryStore::open(&paths).unwrap();
        assert_eq!(reloaded.len(), MAX_TELEMETRY_ENTRIES);
        assert!(reloaded.get("manual:nd_0042", "direct").is_none());
        assert!(reloaded.get("manual:nd_new_2", "direct").is_some());

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn rejects_invalid_inputs_and_unsupported_versions() {
        let paths = temp_data_paths("validation");
        let mut store = NodeTelemetryStore::open(&paths).unwrap();

        assert!(
            store
                .record_observation("", "sha256:r1", "direct", None, None, 100)
                .is_err()
        );
        assert!(
            store
                .record_observation("manual:nd_1", "sha256:r1", "", None, None, 100)
                .is_err()
        );
        // IPv6 address passed as IPv4 observation must be rejected.
        assert!(
            store
                .record_observation(
                    "manual:nd_1",
                    "sha256:r1",
                    "direct",
                    Some(make_v6("2001:db8::1", None, 100)),
                    None,
                    100,
                )
                .is_err()
        );
        // IPv4 address passed as IPv6 observation must be rejected.
        assert!(
            store
                .record_observation(
                    "manual:nd_1",
                    "sha256:r1",
                    "direct",
                    None,
                    Some(make_v4("203.0.113.1", None, 100)),
                    100,
                )
                .is_err()
        );

        DataPaths::ensure_private_dir(&paths.profiles_dir()).unwrap();
        atomic_write_private(
            &paths.node_telemetry_file(),
            br#"{"version":99,"entries":[]}"#,
        )
        .unwrap();
        let err = NodeTelemetryStore::open(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);

        let _ = fs::remove_dir_all(paths.root());
    }
}
