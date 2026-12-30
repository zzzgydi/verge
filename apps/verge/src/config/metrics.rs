//! Permanent per-route node metrics store (`profiles/node-metrics.json`).
//!
//! Entries are retained permanently (no TTL expiry): re-probing a route
//! overwrites its cached metrics for `(node_id, dialers)` where `dialers` is the
//! ordered dialer node ID chain from entry hop to the last relay before landing
//! (`dialers[0] -> ... -> dialers[k-1] -> node_id`, empty for direct).
//!
//! Within the same `revision` (16-hex SHA-256 digest of target + ordered dialer
//! connection parameters, invariant to node/dialer renames), IPv4, IPv6, and
//! `delay_ms` observations are merged independently so a partial probe failure
//! never clobbers previously valid metrics for the same route revision.
//!
//! Capacity is bounded by [`MAX_NODE_METRICS_ENTRIES`] (1,000), evicting the
//! oldest `probed_at` entries when full, and persisted as compact JSON in one
//! atomic batch write.

use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{DataPaths, atomic_write_private, storage_error};
use crate::domain::{AppError, ErrorCode};

pub const NODE_METRICS_VERSION: u32 = 1;
pub const MAX_NODE_METRICS_ENTRIES: usize = 1000;
pub const MAX_NODE_METRICS_FILE_BYTES: usize = 4 * 1024 * 1024;

const ROUTE_REVISION_DOMAIN_PREFIX: &[u8] = b"verge-route-rev:v1\0";
const ROUTE_REVISION_HEX_LEN: usize = 16;

const MAX_NODE_ID_BYTES: usize = 256;
const MAX_DIALER_IDS: usize = 64;
const MAX_REVISION_BYTES: usize = 256;
const MAX_FIELD_BYTES: usize = 256;

/// Compute the deterministic 16-hex-character route revision from pre-computed
/// canonical proxy content fingerprints (`target_fp` and ordered `dialer_fps`
/// from entry hop to immediate dialer).
///
/// Because [`super::compute_proxy_content_fingerprint`] ignores display names
/// and topology keys, renaming the target or any dialer never changes the
/// returned revision, whereas modifying credentials, host/port, transport/TLS
/// options, or dialer ordering produces a different revision.
pub fn compute_route_revision_from_fps(target_fp: &str, dialer_fps: &[&str]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ROUTE_REVISION_DOMAIN_PREFIX);
    hasher.update((target_fp.len() as u64).to_be_bytes());
    hasher.update(target_fp.as_bytes());
    hasher.update((dialer_fps.len() as u64).to_be_bytes());
    for fp in dialer_fps {
        hasher.update((fp.len() as u64).to_be_bytes());
        hasher.update(fp.as_bytes());
    }
    let digest = hex::encode(hasher.finalize());
    digest[..ROUTE_REVISION_HEX_LEN].to_owned()
}

/// Compute the deterministic 16-hex-character route revision from the target
/// proxy mapping and ordered dialer proxy mappings (entry hop to immediate
/// dialer).
pub fn compute_route_revision(
    target: &serde_yaml::Mapping,
    dialers: &[&serde_yaml::Mapping],
) -> String {
    let target_fp = super::compute_proxy_content_fingerprint(target);
    let dialer_fps: Vec<String> = dialers
        .iter()
        .map(|proxy| super::compute_proxy_content_fingerprint(proxy))
        .collect();
    let dialer_fp_refs: Vec<&str> = dialer_fps.iter().map(String::as_str).collect();
    compute_route_revision_from_fps(&target_fp, &dialer_fp_refs)
}

/// Composite lookup key for a cached node metrics entry.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct NodeMetricsKey {
    pub node_id: String,
    #[serde(default)]
    pub dialers: Vec<String>,
}

/// Exit IP/ASN observation for a single IP address family (IPv4 or IPv6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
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

/// Permanent cached node metrics record keyed by `(node_id, dialers)`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeMetricsEntry {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialers: Vec<String>,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<IpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv6: Option<IpFamilyObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    pub probed_at: i64,
}

impl NodeMetricsEntry {
    pub fn key(&self) -> NodeMetricsKey {
        NodeMetricsKey {
            node_id: self.node_id.clone(),
            dialers: self.dialers.clone(),
        }
    }

    /// Returns `true` when the cached entry was recorded against a different
    /// route `revision` than `current_revision`.
    pub fn is_revision_stale(&self, current_revision: &str) -> bool {
        self.revision != current_revision
    }

    /// Returns `true` when at least one metric (IPv4, IPv6, or latency) is present.
    pub fn has_metrics(&self) -> bool {
        self.ipv4.is_some() || self.ipv6.is_some() || self.delay_ms.is_some()
    }
}

/// On-disk JSON schema for `profiles/node-metrics.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodeMetricsFile {
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<NodeMetricsEntry>,
}

impl Default for NodeMetricsFile {
    fn default() -> Self {
        Self {
            version: NODE_METRICS_VERSION,
            entries: Vec::new(),
        }
    }
}

/// Daemon-owned persistent store for `profiles/node-metrics.json`.
#[derive(Clone, Debug)]
pub struct NodeMetricsStore {
    dir: PathBuf,
    path: PathBuf,
    file: NodeMetricsFile,
    by_node_id: HashMap<String, Vec<usize>>,
}

impl NodeMetricsStore {
    fn load_file_typed(path: &Path) -> Result<NodeMetricsFile, super::ConfigLoadError> {
        #[derive(Deserialize)]
        struct NodeMetricsVersionHeader {
            version: u32,
        }
        let Some(bytes) = super::read_bounded_config(path, MAX_NODE_METRICS_FILE_BYTES)? else {
            return Ok(NodeMetricsFile::default());
        };
        let header: NodeMetricsVersionHeader = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
                "node-metrics.json",
                &error,
            )))
        })?;
        if header.version != NODE_METRICS_VERSION {
            return Err(super::ConfigLoadError::Incompatible(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "unsupported node-metrics.json version {} (expected {NODE_METRICS_VERSION})",
                    header.version
                ),
            )));
        }
        let mut parsed: NodeMetricsFile = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
                "node-metrics.json",
                &error,
            )))
        })?;
        validate_and_normalize_loaded_file(&mut parsed)
            .map_err(super::ConfigLoadError::Incompatible)?;
        Ok(parsed)
    }

    /// Open `profiles/node-metrics.json` under `paths`. If the file does not
    /// exist yet, returns an empty in-memory store without writing to disk.
    pub fn open(paths: &DataPaths) -> Result<Self, AppError> {
        Self::open_at(paths.node_metrics_file())
    }

    pub(crate) fn open_with_quarantine(
        paths: &DataPaths,
        quarantine: &mut super::StartupQuarantineSession,
    ) -> Result<Self, AppError> {
        let path = paths.node_metrics_file();
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let file = quarantine.load_or_quarantine(
            &path,
            Self::load_file_typed,
            NodeMetricsFile::default,
        )?;
        let by_node_id = build_node_index(&file.entries);
        Ok(Self {
            dir,
            path,
            file,
            by_node_id,
        })
    }

    /// Open a node metrics store at an explicit file path.
    pub fn open_at(path: impl Into<PathBuf>) -> Result<Self, AppError> {
        let path = path.into();
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let file = Self::load_file_typed(&path).map_err(super::ConfigLoadError::into_app_error)?;
        let by_node_id = build_node_index(&file.entries);
        Ok(Self {
            dir,
            path,
            file,
            by_node_id,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries(&self) -> &[NodeMetricsEntry] {
        &self.file.entries
    }

    pub fn len(&self) -> usize {
        self.file.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.file.entries.is_empty()
    }

    pub fn snapshot_file(&self) -> NodeMetricsFile {
        self.file.clone()
    }

    pub(crate) fn rebind_paths(&mut self, paths: &DataPaths) {
        self.dir = paths.profiles_dir();
        self.path = paths.node_metrics_file();
    }

    /// Lookup a permanent node metrics entry by `(node_id, dialers)` without
    /// scanning unrelated nodes.
    pub fn get(&self, node_id: &str, dialers: &[String]) -> Option<&NodeMetricsEntry> {
        let indices = self.by_node_id.get(node_id)?;
        indices
            .iter()
            .map(|&idx| &self.file.entries[idx])
            .find(|entry| entry.dialers.as_slice() == dialers)
    }

    /// Return the most recently probed metrics entry for `node_id` across all
    /// dialer routes.
    pub fn latest_for_node(&self, node_id: &str) -> Option<&NodeMetricsEntry> {
        let indices = self.by_node_id.get(node_id)?;
        indices
            .iter()
            .map(|&idx| &self.file.entries[idx])
            .max_by(|left, right| {
                left.probed_at
                    .cmp(&right.probed_at)
                    .then_with(|| left.dialers.cmp(&right.dialers))
            })
    }

    /// List all cached dialer route entries for `node_id`, newest `probed_at`
    /// first.
    pub fn list_for_node(&self, node_id: &str) -> Vec<&NodeMetricsEntry> {
        let Some(indices) = self.by_node_id.get(node_id) else {
            return Vec::new();
        };
        let mut matches: Vec<&NodeMetricsEntry> =
            indices.iter().map(|&idx| &self.file.entries[idx]).collect();
        matches.sort_by(|left, right| {
            right
                .probed_at
                .cmp(&left.probed_at)
                .then_with(|| left.dialers.cmp(&right.dialers))
        });
        matches
    }

    /// Record fresh IPv4, IPv6, and/or latency observations for `(node_id, dialers)`.
    ///
    /// - Permanent retention: entries never expire by TTL.
    /// - Same `revision`: independently preserves previously cached IPv4, IPv6,
    ///   and `delay_ms` fields when omitted in the new observation.
    /// - Changed `revision`: replaces the entry cleanly without carrying over
    ///   stale fields from the previous revision.
    /// - Capacity cap: evicts oldest `probed_at` entries only when exceeding
    ///   [`MAX_NODE_METRICS_ENTRIES`].
    #[allow(clippy::too_many_arguments)]
    pub fn record_observation(
        &mut self,
        node_id: &str,
        dialers: &[String],
        revision: &str,
        ipv4: Option<IpFamilyObservation>,
        ipv6: Option<IpFamilyObservation>,
        delay_ms: Option<u32>,
        now: i64,
    ) -> Result<NodeMetricsEntry, AppError> {
        let entry = NodeMetricsEntry {
            node_id: node_id.to_owned(),
            dialers: dialers.to_vec(),
            revision: revision.to_owned(),
            ipv4,
            ipv6,
            delay_ms,
            probed_at: now,
        };
        let normalized_dialers: Vec<String> = dialers.iter().map(|d| d.trim().to_owned()).collect();
        self.record_batch(vec![entry])?;
        self.get(node_id.trim(), &normalized_dialers)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "observation older than retained node metrics",
                )
            })
    }

    /// Atomically validate, merge, evict to <= [`MAX_NODE_METRICS_ENTRIES`], and
    /// persist a batch of node metrics in a single compact JSON write.
    pub fn record_batch(
        &mut self,
        observations: Vec<NodeMetricsEntry>,
    ) -> Result<Vec<bool>, AppError> {
        self.save_batch(observations, false)
    }

    /// A comparison actively measures both IP families and latency. Missing values
    /// mean those tests failed, so they must not inherit earlier measurements.
    pub(super) fn replace_routes(&mut self, rows: Vec<NodeMetricsEntry>) -> Result<(), AppError> {
        self.save_batch(rows, true).map(|_| ())
    }

    fn save_batch(
        &mut self,
        observations: Vec<NodeMetricsEntry>,
        replace: bool,
    ) -> Result<Vec<bool>, AppError> {
        if observations.is_empty() {
            return Ok(Vec::new());
        }
        let mut next = self.file.clone();
        let mut index_by_key: HashMap<NodeMetricsKey, usize> = next
            .entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| (entry.key(), idx))
            .collect();
        let mut applied: Vec<Option<(NodeMetricsKey, i64)>> =
            Vec::with_capacity(observations.len());

        for observation in observations {
            let started_at = observation.probed_at;
            let mut entry = normalize_entry(observation)?;
            let key = entry.key();
            if let Some(&idx) = index_by_key.get(&key) {
                let old = &mut next.entries[idx];
                if old.probed_at > started_at {
                    applied.push(None);
                    continue;
                }
                if !replace && old.probed_at == started_at {
                    let complementary_merge = old.revision == entry.revision
                        && (entry.ipv4.is_none() || old.ipv4.is_none())
                        && (entry.ipv6.is_none() || old.ipv6.is_none())
                        && (entry.delay_ms.is_none() || old.delay_ms.is_none())
                        && ((entry.ipv4.is_some() && old.ipv4.is_none())
                            || (entry.ipv6.is_some() && old.ipv6.is_none())
                            || (entry.delay_ms.is_some() && old.delay_ms.is_none()));
                    if !complementary_merge {
                        applied.push(None);
                        continue;
                    }
                }
                if !replace && old.revision == entry.revision {
                    entry.ipv4 = entry.ipv4.or_else(|| old.ipv4.take());
                    entry.ipv6 = entry.ipv6.or_else(|| old.ipv6.take());
                    entry.delay_ms = entry.delay_ms.or(old.delay_ms);
                }
                entry.probed_at = latest_probe_timestamp(
                    entry.probed_at,
                    entry.ipv4.as_ref(),
                    entry.ipv6.as_ref(),
                );
                let saved_ts = entry.probed_at;
                *old = entry;
                applied.push(Some((key, saved_ts)));
            } else {
                let saved_ts = entry.probed_at;
                let idx = next.entries.len();
                index_by_key.insert(key.clone(), idx);
                next.entries.push(entry);
                applied.push(Some((key, saved_ts)));
            }
        }

        if replace {
            next.entries.retain(NodeMetricsEntry::has_metrics);
        }
        evict_oldest_entries(&mut next.entries, MAX_NODE_METRICS_ENTRIES);
        if next != self.file {
            self.persist_file(&next)?;
            self.by_node_id = build_node_index(&next.entries);
            self.file = next;
        }
        Ok(applied
            .into_iter()
            .map(|item| {
                item.is_some_and(|(key, timestamp)| {
                    self.get(&key.node_id, &key.dialers)
                        .is_some_and(|entry| entry.probed_at == timestamp)
                })
            })
            .collect())
    }

    /// Remove all metrics entries referencing `node_id` (either as landing node
    /// or as a dialer hop). Returns the number of removed entries.
    pub fn remove_node(&mut self, node_id: &str) -> Result<usize, AppError> {
        let mut next = self.file.clone();
        let before = next.entries.len();
        next.entries.retain(|entry| {
            entry.node_id != node_id && !entry.dialers.iter().any(|d| d == node_id)
        });
        let removed = before - next.entries.len();
        if removed == 0 {
            return Ok(0);
        }
        self.persist_file(&next)?;
        self.by_node_id = build_node_index(&next.entries);
        self.file = next;
        Ok(removed)
    }

    /// Remove a single metrics entry for `(node_id, dialers)`.
    pub fn remove_entry(&mut self, node_id: &str, dialers: &[String]) -> Result<bool, AppError> {
        let mut next = self.file.clone();
        let before = next.entries.len();
        next.entries
            .retain(|entry| !(entry.node_id == node_id && entry.dialers.as_slice() == dialers));
        if next.entries.len() == before {
            return Ok(false);
        }
        self.persist_file(&next)?;
        self.by_node_id = build_node_index(&next.entries);
        self.file = next;
        Ok(true)
    }

    /// Clear all node metrics entries and persist the empty store.
    pub fn clear(&mut self) -> Result<(), AppError> {
        if self.file.entries.is_empty() && !self.path.exists() {
            return Ok(());
        }
        let next = NodeMetricsFile::default();
        self.persist_file(&next)?;
        self.by_node_id.clear();
        self.file = next;
        Ok(())
    }

    fn persist_file(&self, file: &NodeMetricsFile) -> Result<(), AppError> {
        let bytes = serde_json::to_vec(file).map_err(storage_error)?;
        if bytes.len() > MAX_NODE_METRICS_FILE_BYTES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "node-metrics.json exceeds {} byte storage limit ({} bytes)",
                    MAX_NODE_METRICS_FILE_BYTES,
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

fn build_node_index(entries: &[NodeMetricsEntry]) -> HashMap<String, Vec<usize>> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::with_capacity(entries.len());
    for (idx, entry) in entries.iter().enumerate() {
        index.entry(entry.node_id.clone()).or_default().push(idx);
    }
    index
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum IpFamily {
    V4,
    V6,
}

fn normalize_entry(mut entry: NodeMetricsEntry) -> Result<NodeMetricsEntry, AppError> {
    entry.node_id = validate_required_token(&entry.node_id, "node_id", MAX_NODE_ID_BYTES)?;
    entry.revision = validate_required_token(&entry.revision, "revision", MAX_REVISION_BYTES)?;
    if entry.dialers.len() > MAX_DIALER_IDS {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("dialers cannot exceed {MAX_DIALER_IDS} hops"),
        ));
    }
    let mut seen_ids = HashSet::with_capacity(entry.dialers.len() + 1);
    seen_ids.insert(entry.node_id.clone());
    let mut normalized_dialers = Vec::with_capacity(entry.dialers.len());
    for raw_dialer in entry.dialers {
        let dialer = validate_required_token(&raw_dialer, "dialers[]", MAX_NODE_ID_BYTES)?;
        if !seen_ids.insert(dialer.clone()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("duplicate or cyclic node_id '{dialer}' in dialers"),
            ));
        }
        normalized_dialers.push(dialer);
    }
    entry.dialers = normalized_dialers;
    entry.ipv4 = entry
        .ipv4
        .map(|obs| normalize_observation(obs, IpFamily::V4))
        .transpose()?;
    entry.ipv6 = entry
        .ipv6
        .map(|obs| normalize_observation(obs, IpFamily::V6))
        .transpose()?;
    entry.delay_ms = entry.delay_ms.filter(|ms| *ms > 0);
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

fn evict_oldest_entries(entries: &mut Vec<NodeMetricsEntry>, max_entries: usize) {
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

fn validate_and_normalize_loaded_file(file: &mut NodeMetricsFile) -> Result<(), AppError> {
    if file.version != NODE_METRICS_VERSION {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "unsupported node-metrics.json version {} (expected {NODE_METRICS_VERSION})",
                file.version
            ),
        ));
    }

    let mut deduped: Vec<NodeMetricsEntry> = Vec::with_capacity(file.entries.len());
    let mut index_by_key: HashMap<NodeMetricsKey, usize> = HashMap::new();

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

    evict_oldest_entries(&mut deduped, MAX_NODE_METRICS_ENTRIES);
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
            "verge-node-metrics-{tag}-{}-{suffix}",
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

    fn make_proxy(name: &str, server: &str, port: u16, password: &str) -> serde_yaml::Mapping {
        let mut map = serde_yaml::Mapping::new();
        map.insert("name".into(), name.into());
        map.insert("type".into(), "socks5".into());
        map.insert("server".into(), server.into());
        map.insert("port".into(), port.into());
        map.insert("password".into(), password.into());
        map
    }

    #[test]
    fn route_revision_is_16_hex_stable_across_renames_and_sensitive_to_params_and_order() {
        let landing_v1 = make_proxy("US Home", "104.28.41.91", 1080, "pass-1");
        let landing_renamed = make_proxy("US Residential Renamed", "104.28.41.91", 1080, "pass-1");
        let landing_pw = make_proxy("US Home", "104.28.41.91", 1080, "pass-2");
        let relay_a = make_proxy("JP-1", "198.51.100.10", 1080, "relay-a");
        let relay_a_renamed = make_proxy("Japan Relay", "198.51.100.10", 1080, "relay-a");
        let relay_b = make_proxy("SG-1", "198.51.100.20", 1080, "relay-b");

        let direct_rev = compute_route_revision(&landing_v1, &[]);
        assert_eq!(direct_rev.len(), 16);
        assert!(
            direct_rev
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_eq!(direct_rev, compute_route_revision(&landing_renamed, &[]));
        assert_ne!(direct_rev, compute_route_revision(&landing_pw, &[]));

        let chain_ab = compute_route_revision(&landing_v1, &[&relay_a, &relay_b]);
        let chain_ab_renamed =
            compute_route_revision(&landing_renamed, &[&relay_a_renamed, &relay_b]);
        let chain_ba = compute_route_revision(&landing_v1, &[&relay_b, &relay_a]);
        assert_eq!(chain_ab.len(), 16);
        assert_eq!(chain_ab, chain_ab_renamed);
        assert_ne!(chain_ab, direct_rev);
        assert_ne!(chain_ab, chain_ba);
    }

    #[test]
    fn persists_permanently_as_compact_json_with_private_permissions() {
        let paths = temp_data_paths("permanent");
        let mut store = NodeMetricsStore::open(&paths).unwrap();
        assert!(store.is_empty());
        assert!(!paths.node_metrics_file().exists());

        // Record an observation with an ancient timestamp (1970-01-01 + 1s).
        // Because node metrics are permanent (no TTL), it must persist and reload intact.
        let ancient_ts = 1;
        let saved = store
            .record_observation(
                "a1b2c3d4",
                &[],
                "0123456789abcdef",
                Some(make_v4("104.28.41.91", Some("residential"), ancient_ts)),
                None,
                Some(42),
                ancient_ts,
            )
            .unwrap();
        assert_eq!(saved.probed_at, ancient_ts);
        assert_eq!(saved.delay_ms, Some(42));
        assert_eq!(
            saved.ipv4.as_ref().and_then(|o| o.ip_type.as_deref()),
            Some("residential")
        );

        let raw_json = fs::read_to_string(paths.node_metrics_file()).unwrap();
        assert!(
            !raw_json.contains('\n'),
            "node-metrics.json must be written as compact JSON"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = fs::metadata(paths.node_metrics_file())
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

        let reloaded = NodeMetricsStore::open(&paths).unwrap();
        assert_eq!(reloaded.len(), 1);
        let entry = reloaded.get("a1b2c3d4", &[]).unwrap();
        assert_eq!(entry.probed_at, ancient_ts);
        assert_eq!(entry.delay_ms, Some(42));
        assert_eq!(entry.ipv4.as_ref().unwrap().ip, "104.28.41.91");
        assert!(!entry.is_revision_stale("0123456789abcdef"));
        assert!(entry.is_revision_stale("fedcba9876543210"));

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn re_probing_merges_ipv4_ipv6_and_delay_independently_on_same_revision() {
        let paths = temp_data_paths("independent-metrics");
        let mut store = NodeMetricsStore::open(&paths).unwrap();

        // 1. Initial probe succeeds for IPv4 only.
        store
            .record_observation(
                "a1b2c3d4",
                &[],
                "rev0000000000001",
                Some(make_v4("203.0.113.10", Some("residential"), 1000)),
                None,
                None,
                1000,
            )
            .unwrap();

        // 2. Delay test succeeds at same timestamp -> merges delay_ms without losing IPv4.
        let with_delay = store
            .record_observation(
                "a1b2c3d4",
                &[],
                "rev0000000000001",
                None,
                None,
                Some(55),
                1000,
            )
            .unwrap();
        assert_eq!(with_delay.ipv4.as_ref().unwrap().ip, "203.0.113.10");
        assert_eq!(with_delay.delay_ms, Some(55));

        // 3. Subsequent IPv6 probe succeeds while IPv4 fails (None):
        //    existing IPv4 AND delay_ms MUST be preserved!
        let merged = store
            .record_observation(
                "a1b2c3d4",
                &[],
                "rev0000000000001",
                None,
                Some(make_v6("2001:db8::10", Some("residential"), 2000)),
                None,
                2000,
            )
            .unwrap();
        assert_eq!(merged.ipv4.as_ref().unwrap().ip, "203.0.113.10");
        assert_eq!(merged.ipv4.as_ref().unwrap().probed_at, 1000);
        assert_eq!(merged.ipv6.as_ref().unwrap().ip, "2001:db8::10");
        assert_eq!(merged.ipv6.as_ref().unwrap().probed_at, 2000);
        assert_eq!(merged.delay_ms, Some(55));
        assert_eq!(merged.probed_at, 2000);

        // 4. Re-probe IPv4 + new delay_ms (IPv6 omitted):
        //    IPv4 and delay_ms are overwritten while existing IPv6 is preserved!
        let overwritten = store
            .record_observation(
                "a1b2c3d4",
                &[],
                "rev0000000000001",
                Some(make_v4("198.51.100.77", Some("isp"), 3000)),
                None,
                Some(38),
                3000,
            )
            .unwrap();
        assert_eq!(overwritten.ipv4.as_ref().unwrap().ip, "198.51.100.77");
        assert_eq!(overwritten.ipv6.as_ref().unwrap().ip, "2001:db8::10");
        assert_eq!(overwritten.delay_ms, Some(38));
        assert_eq!(overwritten.probed_at, 3000);
        assert_eq!(store.len(), 1);

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn batch_is_atomic_and_ignores_older_and_conflicting_tied_probes() {
        let paths = temp_data_paths("batch");
        let mut store = NodeMetricsStore::open(&paths).unwrap();
        let fresh = store
            .record_observation(
                "a1b2c3d4",
                &[],
                "rev0000000000002",
                Some(make_v4("203.0.113.1", None, 200)),
                None,
                Some(30),
                200,
            )
            .unwrap();
        let mut late = fresh.clone();
        late.revision = "rev0000000000001".into();
        late.probed_at = 100;
        let mut tied = late.clone();
        tied.probed_at = 200;
        let mut other = fresh.clone();
        other.node_id = "e5f60718".into();
        let mut invalid = other.clone();
        invalid.node_id.clear();
        assert!(store.record_batch(vec![other.clone(), invalid]).is_err());
        assert_eq!(NodeMetricsStore::open(&paths).unwrap().len(), 1);
        assert_eq!(store.len(), 1);
        assert_eq!(
            store.record_batch(vec![late, tied, other.clone()]).unwrap(),
            [false, false, true]
        );
        let reopened = NodeMetricsStore::open(&paths).unwrap();
        assert_eq!(reopened.entries(), &[fresh, other]);
        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn revision_change_replaces_stale_entry_cleanly_without_carrying_over_old_metrics() {
        let paths = temp_data_paths("revision-replace");
        let mut store = NodeMetricsStore::open(&paths).unwrap();
        let dialers = vec!["11223344".to_owned()];

        store
            .record_observation(
                "a1b2c3d4",
                &dialers,
                "old0000000000001",
                Some(make_v4("203.0.113.1", Some("residential"), 1000)),
                Some(make_v6("2001:db8::1", Some("residential"), 1000)),
                Some(88),
                1000,
            )
            .unwrap();

        // Credentials rotated -> new revision; only IPv4 succeeds.
        // Old IPv6 and old delay_ms MUST NOT bleed into the new revision!
        let replaced = store
            .record_observation(
                "a1b2c3d4",
                &dialers,
                "new0000000000002",
                Some(make_v4("198.51.100.99", Some("datacenter"), 5000)),
                None,
                None,
                5000,
            )
            .unwrap();
        assert_eq!(replaced.revision, "new0000000000002");
        assert_eq!(replaced.ipv4.as_ref().unwrap().ip, "198.51.100.99");
        assert_eq!(replaced.ipv6, None);
        assert_eq!(replaced.delay_ms, None);
        assert_eq!(replaced.probed_at, 5000);
        assert_eq!(store.len(), 1);

        let reloaded = NodeMetricsStore::open(&paths).unwrap();
        let entry = reloaded.get("a1b2c3d4", &dialers).unwrap();
        assert_eq!(entry, &replaced);

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn supports_distinct_ordered_dialer_routes_and_cleanup() {
        let paths = temp_data_paths("lookup-remove");
        let mut store = NodeMetricsStore::open(&paths).unwrap();
        let via_jp = vec!["11111111".to_owned()];
        let via_jp_sg = vec!["11111111".to_owned(), "22222222".to_owned()];
        let via_sg_jp = vec!["22222222".to_owned(), "11111111".to_owned()];

        store
            .record_observation(
                "aaaa0001",
                &[],
                "rev0000000000001",
                Some(make_v4("203.0.113.1", None, 100)),
                None,
                Some(40),
                100,
            )
            .unwrap();
        store
            .record_observation(
                "aaaa0001",
                &via_jp,
                "rev0000000000002",
                Some(make_v4("203.0.113.2", Some("hosting"), 500)),
                None,
                Some(75),
                500,
            )
            .unwrap();
        store
            .record_observation(
                "aaaa0001",
                &via_jp_sg,
                "rev0000000000003",
                Some(make_v4("203.0.113.3", Some("isp"), 600)),
                None,
                Some(120),
                600,
            )
            .unwrap();
        store
            .record_observation(
                "aaaa0001",
                &via_sg_jp,
                "rev0000000000004",
                Some(make_v4("203.0.113.4", Some("isp"), 400)),
                None,
                Some(130),
                400,
            )
            .unwrap();
        store
            .record_observation(
                "bbbb0002",
                &[],
                "rev0000000000005",
                Some(make_v4("198.51.100.5", Some("isp"), 300)),
                None,
                Some(25),
                300,
            )
            .unwrap();

        assert_eq!(store.list_for_node("aaaa0001").len(), 4);
        let latest = store.latest_for_node("aaaa0001").unwrap();
        assert_eq!(latest.dialers, via_jp_sg);
        assert_eq!(latest.probed_at, 600);
        assert_eq!(
            store.get("aaaa0001", &via_sg_jp).unwrap().delay_ms,
            Some(130)
        );

        // Removing dialer 22222222 removes only routes that depended on it.
        assert_eq!(store.remove_node("22222222").unwrap(), 2);
        assert_eq!(store.list_for_node("aaaa0001").len(), 2);
        assert!(store.get("aaaa0001", &via_jp).is_some());

        // Removing landing node removes all remaining routes for it.
        let removed = store.remove_node("aaaa0001").unwrap();
        assert_eq!(removed, 2);
        assert!(store.latest_for_node("aaaa0001").is_none());
        assert_eq!(store.len(), 1);
        assert!(store.get("bbbb0002", &[]).is_some());

        assert_eq!(store.remove_node("deadbeef").unwrap(), 0);

        store.clear().unwrap();
        assert!(store.is_empty());
        let reloaded = NodeMetricsStore::open(&paths).unwrap();
        assert!(reloaded.is_empty());

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn evicts_oldest_probed_at_entries_when_exceeding_max_capacity() {
        let paths = temp_data_paths("eviction");
        DataPaths::ensure_private_dir(&paths.profiles_dir()).unwrap();

        let mut seed_entries = Vec::with_capacity(MAX_NODE_METRICS_ENTRIES);
        for index in 0..MAX_NODE_METRICS_ENTRIES {
            let probed_at = if index == 42 {
                10 // oldest
            } else if index == 500 {
                20 // second oldest
            } else if index == 999 {
                30 // third oldest
            } else {
                1_000 + index as i64
            };
            seed_entries.push(NodeMetricsEntry {
                node_id: format!("{index:08x}"),
                dialers: Vec::new(),
                revision: "0123456789abcdef".to_owned(),
                ipv4: Some(make_v4("203.0.113.1", None, probed_at)),
                ipv6: None,
                delay_ms: Some(50),
                probed_at,
            });
        }
        let seed_file = NodeMetricsFile {
            version: NODE_METRICS_VERSION,
            entries: seed_entries,
        };
        atomic_write_private(
            &paths.node_metrics_file(),
            &serde_json::to_vec(&seed_file).unwrap(),
        )
        .unwrap();

        let mut store = NodeMetricsStore::open(&paths).unwrap();
        assert_eq!(store.len(), MAX_NODE_METRICS_ENTRIES);

        for extra in 0..3 {
            let ts = 10_000 + extra;
            store
                .record_observation(
                    &format!("ffff000{extra}"),
                    &[],
                    "0123456789abcdef",
                    Some(make_v4("198.51.100.1", Some("residential"), ts)),
                    None,
                    Some(33),
                    ts,
                )
                .unwrap();
            assert_eq!(store.len(), MAX_NODE_METRICS_ENTRIES);
        }

        assert!(store.get(&format!("{:08x}", 42), &[]).is_none());
        assert!(store.get(&format!("{:08x}", 500), &[]).is_none());
        assert!(store.get(&format!("{:08x}", 999), &[]).is_none());
        assert!(store.get(&format!("{:08x}", 0), &[]).is_some());
        assert!(store.get("ffff0000", &[]).is_some());
        assert!(store.get("ffff0002", &[]).is_some());

        let reloaded = NodeMetricsStore::open(&paths).unwrap();
        assert_eq!(reloaded.len(), MAX_NODE_METRICS_ENTRIES);
        assert!(reloaded.get(&format!("{:08x}", 42), &[]).is_none());
        assert!(reloaded.get("ffff0002", &[]).is_some());

        let _ = fs::remove_dir_all(paths.root());
    }

    #[test]
    fn rejects_invalid_inputs_and_unsupported_versions() {
        let paths = temp_data_paths("validation");
        let mut store = NodeMetricsStore::open(&paths).unwrap();

        assert!(
            store
                .record_observation("", &[], "0123456789abcdef", None, None, None, 100)
                .is_err()
        );
        assert!(
            store
                .record_observation(
                    "a1b2c3d4",
                    &["".into()],
                    "0123456789abcdef",
                    None,
                    None,
                    None,
                    100
                )
                .is_err()
        );
        // Self-cycle in dialers must be rejected.
        assert!(
            store
                .record_observation(
                    "a1b2c3d4",
                    &["a1b2c3d4".into()],
                    "0123456789abcdef",
                    None,
                    None,
                    None,
                    100
                )
                .is_err()
        );
        // Duplicate dialers must be rejected.
        assert!(
            store
                .record_observation(
                    "a1b2c3d4",
                    &["11111111".into(), "11111111".into()],
                    "0123456789abcdef",
                    None,
                    None,
                    None,
                    100
                )
                .is_err()
        );
        // IPv6 address passed as IPv4 observation must be rejected.
        assert!(
            store
                .record_observation(
                    "a1b2c3d4",
                    &[],
                    "0123456789abcdef",
                    Some(make_v6("2001:db8::1", None, 100)),
                    None,
                    None,
                    100,
                )
                .is_err()
        );
        // IPv4 address passed as IPv6 observation must be rejected.
        assert!(
            store
                .record_observation(
                    "a1b2c3d4",
                    &[],
                    "0123456789abcdef",
                    None,
                    Some(make_v4("203.0.113.1", None, 100)),
                    None,
                    100,
                )
                .is_err()
        );

        DataPaths::ensure_private_dir(&paths.profiles_dir()).unwrap();
        atomic_write_private(
            &paths.node_metrics_file(),
            br#"{"version":99,"entries":[]}"#,
        )
        .unwrap();
        let err = NodeMetricsStore::open(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::StorageFailed);

        let _ = fs::remove_dir_all(paths.root());
    }
}
