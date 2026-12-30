//! Independent manual node pool (`profiles/nodes.json`), canonical proxy
//! fingerprinting, YAML/URI importers, all-origin hidden state, and pipeline
//! delete reference guard.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::{
    DataPaths, atomic_write_private, ensure_no_redacted_placeholders,
    pipeline::redact::validate_proxy_placeholder_restore_binding, redact_yaml_value,
    restore_redacted_yaml_value, storage_error,
};
use crate::domain::{AppError, ErrorCode, ProfileId};

pub mod fingerprint;
pub mod import;

#[cfg(test)]
mod tests;

pub use fingerprint::{
    compute_auto_name, compute_endpoint_fingerprint, compute_proxy_content_fingerprint,
};
pub use import::{ImportedProxy, parse_proxy_uri, parse_proxy_yaml};

pub const NODES_FILE_VERSION: u32 = 1;
pub const NODE_ID_LEN: usize = 8;
pub const MAX_NODES_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MANUAL_NODES: usize = 2048;
const MAX_HIDDEN_REFS: usize = 8192;
const MAX_TAGS_PER_NODE: usize = 32;
const MAX_TAG_LEN: usize = 64;
const MAX_NODE_REF_LEN: usize = 256;

/// On-disk JSON schema for `profiles/nodes.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodesFile {
    pub version: u32,
    pub revision: u64,
    pub nodes: Vec<ManualNodeRecord>,
    #[serde(default)]
    pub hidden_refs: Vec<String>,
}

impl Default for NodesFile {
    fn default() -> Self {
        Self {
            version: NODES_FILE_VERSION,
            revision: 0,
            nodes: Vec::new(),
            hidden_refs: Vec::new(),
        }
    }
}

pub(crate) fn is_dialer_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("dialer-proxy") || key.eq_ignore_ascii_case("dialer_proxy")
}

/// Mihomo accepts both spellings. All chain consumers need a single, unambiguous edge.
pub(crate) fn normalize_dialer_key(map: &mut serde_yaml::Mapping) -> Result<(), AppError> {
    let mut keys = map
        .keys()
        .filter_map(serde_yaml::Value::as_str)
        .filter(|k| is_dialer_key(k));
    let Some(key) = keys.next() else {
        return Ok(());
    };
    if keys.next().is_some() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "conflicting dialer-proxy fields",
        ));
    }
    if key != "dialer-proxy" {
        let key = key.to_owned();
        if let Some(value) = map.remove(&key) {
            map.insert("dialer-proxy".into(), value);
        }
    }
    Ok(())
}

/// Persistent manual node entry stored in `profiles/nodes.json`.
///
/// `auto_name` and `content_fp` are intentionally NEVER persisted to disk:
/// - when `display_name` is `None`, [`ManualNodeRecord::effective_name`] computes
///   `PROTO · server:port` on demand;
/// - `content_fp` is kept as a runtime field and recomputed from `proxy` on load
///   and upsert.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ManualNodeRecord {
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    pub proxy: serde_yaml::Value,
    #[serde(skip)]
    pub content_fp: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Deserialize)]
struct PersistedManualNodeRecord {
    node_id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    tags: Vec<String>,
    proxy: serde_yaml::Value,
    created_at: i64,
    updated_at: i64,
}

impl<'de> Deserialize<'de> for ManualNodeRecord {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = PersistedManualNodeRecord::deserialize(deserializer)?;
        let content_fp = raw
            .proxy
            .as_mapping()
            .map(compute_proxy_content_fingerprint)
            .unwrap_or_default();
        Ok(Self {
            node_id: raw.node_id,
            display_name: raw.display_name,
            hidden: raw.hidden,
            tags: raw.tags,
            proxy: raw.proxy,
            content_fp,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        })
    }
}

impl ManualNodeRecord {
    /// Returns the underlying Mihomo proxy mapping if valid.
    pub fn proxy_mapping(&self) -> Option<&serde_yaml::Mapping> {
        self.proxy.as_mapping()
    }

    /// Returns the user-assigned `display_name` when present, or computes the
    /// runtime-only `PROTO · server:port` fallback name.
    pub fn effective_name(&self) -> String {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.proxy
                    .as_mapping()
                    .map(compute_auto_name)
                    .unwrap_or_else(|| self.node_id.clone())
            })
    }

    /// Returns the advisory `(protocol, server, port)` endpoint grouping key.
    pub fn endpoint_fp(&self) -> Option<String> {
        self.proxy
            .as_mapping()
            .and_then(compute_endpoint_fingerprint)
    }
}

/// Input payload for creating or updating a manual node in [`NodeStore`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct UpsertManualNodeInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    pub proxy: serde_yaml::Value,
}

struct PreparedManualNodeUpsert {
    node_id: Option<String>,
    display_name: Option<String>,
    hidden: Option<bool>,
    tags: Option<Vec<String>>,
    proxy: serde_yaml::Value,
    content_fp: String,
}

impl From<ImportedProxy> for UpsertManualNodeInput {
    fn from(imported: ImportedProxy) -> Self {
        Self {
            node_id: None,
            display_name: imported.suggested_name,
            hidden: None,
            tags: None,
            proxy: serde_yaml::Value::Mapping(imported.proxy),
        }
    }
}

/// A pipeline step reference to a manual `node_id`, passed into
/// [`NodeStore::delete`] to enforce the delete reference guard across all
/// enabled and disabled pipelines.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NodePipelineReference {
    pub scope: String,
    pub step_id: String,
    pub step_name: String,
    pub step_enabled: bool,
}

/// Daemon-owned persistent store for `profiles/nodes.json`.
#[derive(Clone, Debug)]
pub struct NodeStore {
    dir: PathBuf,
    path: PathBuf,
    file: NodesFile,
    node_positions: HashMap<String, usize>,
    hidden_refs: HashSet<String>,
}

impl NodeStore {
    fn from_file(dir: PathBuf, path: PathBuf, file: NodesFile) -> Self {
        let mut store = Self {
            dir,
            path,
            file,
            node_positions: HashMap::new(),
            hidden_refs: HashSet::new(),
        };
        store.rebuild_indices();
        store
    }

    fn rebuild_indices(&mut self) {
        self.node_positions = self
            .file
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.node_id.clone(), index))
            .collect();
        self.hidden_refs = self.file.hidden_refs.iter().cloned().collect();
    }

    /// Open `profiles/nodes.json` under `paths`. If the file does not exist yet,
    /// returns an empty in-memory store at revision `0` without writing to disk.
    fn load_file_typed(path: &Path) -> Result<NodesFile, super::ConfigLoadError> {
        #[derive(Deserialize)]
        struct NodesVersionHeader {
            version: u32,
        }
        let Some(bytes) = super::read_bounded_config(path, MAX_NODES_FILE_BYTES)? else {
            return Ok(NodesFile::default());
        };
        let header: NodesVersionHeader = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
                "nodes.json",
                &error,
            )))
        })?;
        if header.version != NODES_FILE_VERSION {
            return Err(super::ConfigLoadError::Incompatible(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "unsupported nodes.json version {} (expected {NODES_FILE_VERSION})",
                    header.version
                ),
            )));
        }
        let parsed: NodesFile = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(storage_error(super::format_serde_json_error(
                "nodes.json",
                &error,
            )))
        })?;
        validate_loaded_nodes_file(&parsed).map_err(super::ConfigLoadError::Incompatible)?;
        Ok(parsed)
    }

    pub fn open(paths: &DataPaths) -> Result<Self, AppError> {
        let dir = paths.profiles_dir();
        let path = paths.nodes_file();
        let file = Self::load_file_typed(&path).map_err(super::ConfigLoadError::into_app_error)?;
        Ok(Self::from_file(dir, path, file))
    }

    pub(crate) fn open_with_quarantine(
        paths: &DataPaths,
        quarantine: &mut super::StartupQuarantineSession,
    ) -> Result<Self, AppError> {
        let dir = paths.profiles_dir();
        let path = paths.nodes_file();
        let file =
            quarantine.load_or_quarantine(&path, Self::load_file_typed, NodesFile::default)?;
        Ok(Self::from_file(dir, path, file))
    }

    pub fn revision(&self) -> u64 {
        self.file.revision
    }

    pub fn list(&self) -> &[ManualNodeRecord] {
        &self.file.nodes
    }

    pub fn get(&self, node_id: &str) -> Option<&ManualNodeRecord> {
        self.node_positions
            .get(node_id)
            .map(|&index| &self.file.nodes[index])
    }

    pub fn hidden_refs(&self) -> &[String] {
        &self.file.hidden_refs
    }

    pub fn is_ref_hidden(&self, node_ref: &str) -> bool {
        self.hidden_refs.contains(node_ref)
    }

    /// Restore `[REDACTED]` placeholders in an agent-supplied `proxy` value from
    /// the existing on-disk record identified by `node_id`, then fail closed if
    /// any unresolved placeholder remains.
    pub fn snapshot_file(&self) -> NodesFile {
        self.file.clone()
    }

    pub(crate) fn rebind_paths(&mut self, paths: &DataPaths) {
        self.dir = paths.profiles_dir();
        self.path = paths.nodes_file();
    }

    /// Roll back `profiles/nodes.json` to an exact prior snapshot (preserving
    /// revision) after a failed validation or runtime reload.
    pub fn rollback_file(&mut self, mut previous: NodesFile) -> Result<(), AppError> {
        hydrate_missing_content_fps(&mut previous.nodes);
        validate_loaded_nodes_file(&previous)?;
        if previous == NodesFile::default() && !self.path.exists() {
            self.file = previous;
            self.rebuild_indices();
            return Ok(());
        }
        self.persist_file(previous)
    }

    /// Restore node pool contents (used by MCP UndoRing v2) while advancing
    /// `revision` monotonically so stale CAS tokens remain rejected.
    pub fn restore_contents(
        &mut self,
        mut nodes: Vec<ManualNodeRecord>,
        hidden_refs: Vec<String>,
    ) -> Result<u64, AppError> {
        hydrate_missing_content_fps(&mut nodes);
        let next = NodesFile {
            version: NODES_FILE_VERSION,
            revision: next_revision(self.file.revision)?,
            nodes,
            hidden_refs,
        };
        validate_loaded_nodes_file(&next)?;
        self.persist_file(next)?;
        Ok(self.file.revision)
    }

    pub fn restore_proxy_placeholders(
        &self,
        node_id: Option<&str>,
        proxy: &mut serde_yaml::Value,
    ) -> Result<usize, AppError> {
        let has_placeholders = yaml_contains_redacted_placeholder(proxy);
        let restored = if has_placeholders {
            if let Some(id) = node_id {
                let existing = self.get(id).ok_or_else(|| {
                    AppError::new(ErrorCode::NotFound, format!("manual node '{id}' not found"))
                })?;
                validate_proxy_placeholder_restore_binding(
                    &existing.proxy,
                    proxy,
                    &format!("manual node '{id}'"),
                )?;
                restore_redacted_yaml_value(&existing.proxy, proxy)?
            } else {
                0
            }
        } else {
            0
        };
        ensure_no_redacted_placeholders(proxy, "proxy", "manual node proxy")?;
        Ok(restored)
    }

    /// Insert a new manual node (`node_id: None`) or update an existing manual
    /// node in place (`node_id: Some(id)`).
    ///
    /// When updating an existing node, `node_id` and `created_at` remain
    /// unchanged even when credentials/session parameters rotate, while
    /// `content_fp` is recomputed from the normalized proxy mapping.
    pub fn upsert(
        &mut self,
        input: UpsertManualNodeInput,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<ManualNodeRecord, AppError> {
        let mut saved = self.upsert_batch(vec![input], expected_revision, now)?;
        Ok(saved.remove(0))
    }

    /// Insert one or more new manual nodes (`node_id: None`) atomically in a
    /// single disk write and single revision bump, or update a single existing
    /// manual node (`inputs.len() == 1` with `node_id: Some(id)`).
    ///
    /// All entries are validated before mutating or persisting `nodes.json` so
    /// the entire batch succeeds or fails atomically. Duplicate proxy contents
    /// are permitted and each entry receives its own distinct 8-char hex ID.
    pub fn upsert_batch(
        &mut self,
        inputs: Vec<UpsertManualNodeInput>,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<Vec<ManualNodeRecord>, AppError> {
        self.upsert_batch_avoiding(inputs, expected_revision, now, &HashSet::new())
    }

    pub(crate) fn upsert_batch_avoiding(
        &mut self,
        inputs: Vec<UpsertManualNodeInput>,
        expected_revision: Option<u64>,
        now: i64,
        reserved_ids: &HashSet<String>,
    ) -> Result<Vec<ManualNodeRecord>, AppError> {
        self.check_revision(expected_revision)?;

        if inputs.is_empty() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "manual node upsert batch must not be empty",
            ));
        }

        let is_batch = inputs.len() > 1;
        if is_batch && inputs.iter().any(|input| input.node_id.is_some()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "batch manual node import cannot specify 'node_id'",
            ));
        }

        let new_count = inputs.iter().filter(|item| item.node_id.is_none()).count();
        self.check_capacity(new_count)?;
        let mut prepared = Vec::with_capacity(inputs.len());
        for (index, input) in inputs.into_iter().enumerate() {
            let wrap_err = |err: AppError| {
                if is_batch {
                    AppError::new(
                        err.code,
                        format!("manual node entry #{index}: {}", err.message),
                    )
                } else {
                    err
                }
            };

            let display_name =
                import::validate_optional_display_name(input.display_name.as_deref())
                    .map_err(wrap_err)?;
            let normalized_tags = match input.tags {
                Some(tags) => Some(normalize_tags(tags).map_err(wrap_err)?),
                None => None,
            };

            let serde_yaml::Value::Mapping(raw_map) = input.proxy else {
                return Err(wrap_err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "manual node 'proxy' must be a YAML/JSON object mapping",
                )));
            };
            let normalized_map =
                import::validate_and_normalize_proxy_mapping(raw_map).map_err(wrap_err)?;
            let content_fp = compute_proxy_content_fingerprint(&normalized_map);
            let proxy_value = serde_yaml::Value::Mapping(normalized_map);

            prepared.push(PreparedManualNodeUpsert {
                node_id: input.node_id,
                display_name,
                hidden: input.hidden,
                tags: normalized_tags,
                proxy: proxy_value,
                content_fp,
            });
        }

        let mut next = self.file.clone();
        let mut used_ids = if new_count > 0 {
            let mut set = HashSet::with_capacity(reserved_ids.len() + next.nodes.len() + new_count);
            for id in reserved_ids {
                set.insert(id.clone());
            }
            for node in &next.nodes {
                set.insert(node.node_id.clone());
            }
            set
        } else {
            HashSet::new()
        };
        let mut saved_records = Vec::with_capacity(prepared.len());
        for item in prepared {
            let saved_record = if let Some(target_id) = item.node_id {
                let index = self.node_positions.get(&target_id).ok_or_else(|| {
                    AppError::new(
                        ErrorCode::NotFound,
                        format!("manual node '{target_id}' not found"),
                    )
                })?;

                let record = &mut next.nodes[*index];
                record.display_name = item.display_name;
                if let Some(hidden) = item.hidden {
                    record.hidden = hidden;
                }
                if let Some(tags) = item.tags {
                    record.tags = tags;
                }
                record.proxy = item.proxy;
                record.content_fp = item.content_fp;
                record.updated_at = now;
                record.clone()
            } else {
                let node_id = allocate_unique_node_id_from_set(&mut used_ids)?;
                let record = ManualNodeRecord {
                    node_id,
                    display_name: item.display_name,
                    hidden: item.hidden.unwrap_or(false),
                    tags: item.tags.unwrap_or_default(),
                    proxy: item.proxy,
                    content_fp: item.content_fp,
                    created_at: now,
                    updated_at: now,
                };
                next.nodes.push(record.clone());
                record
            };
            saved_records.push(saved_record);
        }

        next.revision = next_revision(next.revision)?;
        self.persist_file(next)?;
        Ok(saved_records)
    }

    /// Toggle the `hidden` flag on a manual node identified by `node_id`.
    pub fn set_manual_hidden(
        &mut self,
        node_id: &str,
        hidden: bool,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<ManualNodeRecord, AppError> {
        self.check_revision(expected_revision)?;

        let index = self.node_positions.get(node_id).ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("manual node '{node_id}' not found"),
            )
        })?;

        let mut next = self.file.clone();
        let record = &mut next.nodes[*index];
        record.hidden = hidden;
        record.updated_at = now;
        let updated = record.clone();

        next.revision = next_revision(next.revision)?;
        self.persist_file(next)?;
        Ok(updated)
    }

    /// Hide or unhide a non-manual node reference (`sub:<profile_id>:<node_id>`
    /// or `provider:<profile_id>:<provider>:<name>`) in `hidden_refs`.
    ///
    /// Returns `Ok(true)` if the persisted hidden set changed, or `Ok(false)` if
    /// `node_ref` was already in the requested state.
    pub fn set_ref_hidden(
        &mut self,
        node_ref: &str,
        hidden: bool,
        expected_revision: Option<u64>,
    ) -> Result<bool, AppError> {
        self.check_revision(expected_revision)?;
        let normalized_ref = validate_node_ref(node_ref)?;

        if self.is_ref_hidden(&normalized_ref) == hidden {
            return Ok(false);
        }
        let mut next = self.file.clone();
        if hidden {
            if next.hidden_refs.len() >= MAX_HIDDEN_REFS {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("hidden node references limit reached ({MAX_HIDDEN_REFS})"),
                ));
            }
            next.hidden_refs.push(normalized_ref);
        } else {
            next.hidden_refs.retain(|item| item != &normalized_ref);
        }

        next.revision = next_revision(next.revision)?;
        self.persist_file(next)?;
        Ok(true)
    }

    /// Delete a manual node by `node_id`.
    ///
    /// If `references` is non-empty, deletion is blocked with `ErrorCode::Conflict`
    /// listing every referencing `(scope, step_id, step_name)` and suggesting
    /// hiding the node instead (`hidden: true`).
    pub fn delete(
        &mut self,
        node_id: &str,
        references: &[NodePipelineReference],
        expected_revision: Option<u64>,
    ) -> Result<(), AppError> {
        self.check_revision(expected_revision)?;

        let Some(&index) = self.node_positions.get(node_id) else {
            return Err(AppError::new(
                ErrorCode::NotFound,
                format!("manual node '{node_id}' not found"),
            ));
        };

        if !references.is_empty() {
            let details: Vec<String> = references
                .iter()
                .map(|r| {
                    let state = if r.step_enabled {
                        "enabled"
                    } else {
                        "disabled"
                    };
                    format!(
                        "{}: step '{}' (\"{}\", {state})",
                        r.scope, r.step_id, r.step_name
                    )
                })
                .collect();
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "cannot delete manual node '{node_id}' because it is referenced by {} pipeline step(s): [{}]; hide the node instead (hidden: true) or remove those pipeline references first",
                    references.len(),
                    details.join("; ")
                ),
            ));
        }

        let mut next = self.file.clone();
        next.nodes.remove(index);
        next.revision = next_revision(next.revision)?;
        self.persist_file(next)?;
        Ok(())
    }

    pub(crate) fn check_capacity(&self, new_count: usize) -> Result<(), AppError> {
        if self.file.nodes.len().saturating_add(new_count) > MAX_MANUAL_NODES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("manual node pool limit reached ({MAX_MANUAL_NODES} nodes)"),
            ));
        }

        Ok(())
    }

    fn check_revision(&self, expected_revision: Option<u64>) -> Result<(), AppError> {
        if let Some(expected) = expected_revision
            && expected != self.file.revision
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "nodes.json revision mismatch: expected {expected}, actual {}",
                    self.file.revision
                ),
            ));
        }
        Ok(())
    }

    fn persist_file(&mut self, file: NodesFile) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(&file).map_err(storage_error)?;
        if bytes.len() > MAX_NODES_FILE_BYTES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "nodes.json exceeds {} byte storage limit ({} bytes)",
                    MAX_NODES_FILE_BYTES,
                    bytes.len()
                ),
            ));
        }
        DataPaths::ensure_private_dir(&self.dir).map_err(storage_error)?;
        atomic_write_private(&self.path, &bytes).map_err(storage_error)?;
        self.file = file;
        self.rebuild_indices();
        Ok(())
    }
}

/// Produce a credential-redacted JSON projection of a [`ManualNodeRecord`] safe
/// for MCP responses.
///
/// Redacts all sensitive `proxy` fields via `redact_yaml_value` and exposes
/// `effective_name` (falling back to `compute_auto_name`), `endpoint_fp`,
/// `hidden`, `tags`, and `content_fp` without leaking plaintext secrets.
pub fn redact_manual_node_for_mcp(node: &ManualNodeRecord) -> serde_json::Value {
    let redacted_proxy = redact_yaml_value(&node.proxy);
    let redacted_proxy_json =
        serde_json::to_value(redacted_proxy).unwrap_or(serde_json::Value::Null);
    serde_json::json!({
        "node_id": node.node_id,
        "display_name": node.display_name,
        "effective_name": node.effective_name(),
        "hidden": node.hidden,
        "tags": node.tags,
        "proxy": redacted_proxy_json,
        "content_fp": node.content_fp,
        "endpoint_fp": node.endpoint_fp(),
        "created_at": node.created_at,
        "updated_at": node.updated_at,
    })
}

fn validate_loaded_nodes_file(file: &NodesFile) -> Result<(), AppError> {
    if file.version != NODES_FILE_VERSION {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "unsupported nodes.json version {} (expected {NODES_FILE_VERSION})",
                file.version
            ),
        ));
    }
    if file.nodes.len() > MAX_MANUAL_NODES {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "nodes.json contains {} nodes, exceeding limit {MAX_MANUAL_NODES}",
                file.nodes.len()
            ),
        ));
    }
    if file.hidden_refs.len() > MAX_HIDDEN_REFS {
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "nodes.json contains {} hidden_refs, exceeding limit {MAX_HIDDEN_REFS}",
                file.hidden_refs.len()
            ),
        ));
    }

    let mut seen_ids = HashSet::with_capacity(file.nodes.len());
    for record in &file.nodes {
        if !is_valid_node_id(&record.node_id) {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("nodes.json contains invalid node_id '{}'", record.node_id),
            ));
        }
        if !seen_ids.insert(record.node_id.as_str()) {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("nodes.json contains duplicate node_id '{}'", record.node_id),
            ));
        }
        if !record.proxy.is_mapping() {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "nodes.json record '{}' has non-mapping proxy definition",
                    record.node_id
                ),
            ));
        }
    }
    Ok(())
}

fn hydrate_missing_content_fps(nodes: &mut [ManualNodeRecord]) {
    for record in nodes {
        if record.content_fp.is_empty()
            && let Some(map) = record.proxy.as_mapping()
        {
            record.content_fp = compute_proxy_content_fingerprint(map);
        }
    }
}

/// Validates a unified pool node ID: 8 lowercase hexadecimal characters without prefix.
pub fn is_valid_node_id(node_id: &str) -> bool {
    node_id.len() == NODE_ID_LEN
        && node_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn allocate_unique_node_id_from_set(
    used: &mut HashSet<String>,
) -> Result<String, AppError> {
    for _ in 0..64 {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(storage_error)?;
        let candidate = hex::encode(bytes);
        if used.insert(candidate.clone()) {
            return Ok(candidate);
        }
    }
    Err(storage_error(
        "failed to allocate unique 8-char hex node_id",
    ))
}

pub(crate) fn normalize_tags(tags: Vec<String>) -> Result<Vec<String>, AppError> {
    let mut normalized = Vec::with_capacity(tags.len());
    let mut seen = HashSet::with_capacity(tags.len());

    for raw in tags {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.len() > MAX_TAG_LEN {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("node tag exceeds {MAX_TAG_LEN} bytes"),
            ));
        }
        if trimmed.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "node tag must not contain control characters",
            ));
        }
        let owned = trimmed.to_owned();
        if seen.insert(owned.clone()) {
            normalized.push(owned);
        }
    }

    if normalized.len() > MAX_TAGS_PER_NODE {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("node cannot have more than {MAX_TAGS_PER_NODE} tags"),
        ));
    }

    Ok(normalized)
}

fn validate_node_ref(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "node_ref must not be empty",
        ));
    }
    if trimmed.len() > MAX_NODE_REF_LEN {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("node_ref exceeds {MAX_NODE_REF_LEN} bytes"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "node_ref must not contain control characters",
        ));
    }
    let valid = if let Some(rest) = trimmed.strip_prefix("sub:") {
        rest.split_once(':').is_some_and(|(profile_id, node_id)| {
            !profile_id.is_empty()
                && profile_id == profile_id.trim()
                && ProfileId::parse(profile_id).is_ok()
                && is_valid_node_id(node_id)
        })
    } else if let Some(rest) = trimmed.strip_prefix("provider:") {
        !rest.is_empty()
    } else {
        false
    };
    if !valid {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "invalid hidden node_ref '{trimmed}': expected 'sub:<profile_id>:<node_id>' or 'provider:<profile_id>:<provider>:<name>'"
            ),
        ));
    }
    Ok(trimmed.to_owned())
}

fn next_revision(current: u64) -> Result<u64, AppError> {
    current
        .checked_add(1)
        .ok_or_else(|| storage_error("nodes.json revision overflow"))
}

/// Reject reserved controller, dangerous inbound, or protected network keys
/// when an untrusted Agent upserts a manual proxy node.
pub fn validate_agent_proxy_mapping(proxy: &serde_yaml::Value) -> Result<(), AppError> {
    let Some(map) = proxy.as_mapping() else {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "manual node 'proxy' must be a YAML/JSON object mapping",
        ));
    };
    for (raw_key, val) in map {
        let Some(key) = raw_key.as_str() else {
            continue;
        };
        if super::RESERVED_PIPELINE_KEYS.contains(&key)
            || super::DANGEROUS_AGENT_INBOUND_CONTROL_KEYS.contains(&key)
        {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!("agent manual node writes cannot set reserved or dangerous key '{key}'"),
            ));
        }
        if super::PROTECTED_AGENT_NETWORK_KEYS.contains(&key) {
            if key == "port" || (key == "tls" && val.is_bool()) {
                continue;
            }
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                format!("agent manual node writes cannot set protected network key '{key}'"),
            ));
        }
    }
    Ok(())
}

fn yaml_contains_redacted_placeholder(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::String(text) => {
            text.contains("[REDACTED]")
                || text.contains("[REDACTED_URL]")
                || text.contains("[REDACTED_SECRET]")
                || text.contains("[REDACTED TAILSCALE CREDENTIAL]")
        }
        serde_yaml::Value::Mapping(map) => map.iter().any(|(k, v)| {
            yaml_contains_redacted_placeholder(k) || yaml_contains_redacted_placeholder(v)
        }),
        serde_yaml::Value::Sequence(items) => items.iter().any(yaml_contains_redacted_placeholder),
        serde_yaml::Value::Tagged(tagged) => yaml_contains_redacted_placeholder(&tagged.value),
        _ => false,
    }
}
