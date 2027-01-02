use super::*;
use crate::script::{ProfileScript, ScriptPreview};
use sha2::{Digest, Sha256};

/// Orthogonal 3-state script representation on disk:
/// - `published`: `profiles/global-script.js` or `profiles/<id>/script.js`
/// - `draft`: on-demand `profiles/global-script.draft.js` or `profiles/<id>/script.draft.js`
/// - `revision`: content-addressed CAS token distinguishing absent vs empty files
///
/// The third orthogonal dimension (enabled toggle: `global_script_enabled` /
/// `profile.script_enabled`) lives in `profiles/profiles.json`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ScriptState {
    pub published: Option<String>,
    pub draft: Option<String>,
    pub revision: String,
}

impl ScriptState {
    /// Returns the source shown in the script editor.
    ///
    /// When `.draft.js` does not exist (`draft: None`), falls back to `published`.
    /// An explicit empty `.draft.js` (`draft: Some("")`) is preserved as `Some("")`,
    /// distinct from an absent draft.
    pub fn editor_source(&self) -> Option<&str> {
        self.draft.as_deref().or(self.published.as_deref())
    }

    pub fn has_unpublished_draft(&self) -> bool {
        self.draft.is_some()
    }
}

pub(super) enum CompileMode<'a> {
    Runtime,
    MergePreview,
    ScriptPreview(Option<&'a ProfileId>, Option<&'a str>),
}

const SCRIPT_CACHE_VERSION: &[u8] = b"boa-0.22-api-4\0";

#[derive(Serialize, Deserialize)]
struct CachedScriptCompilation {
    yaml: String,
    logs: Vec<String>,
    #[serde(default)]
    pipeline_logs: Vec<String>,
    #[serde(default)]
    warnings: Vec<pipeline::PipelineWarning>,
}

struct Sha256Writer<'a>(&'a mut Sha256);

impl io::Write for Sha256Writer<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Snapshot file steps once so the cache key and Boa see identical source.
/// Inline-only pipelines borrow their existing configuration.
fn resolve_script_files<'a>(
    pipeline: &'a PipelineConfig,
    root: &Path,
) -> Result<std::borrow::Cow<'a, PipelineConfig>, AppError> {
    let mut resolved = std::borrow::Cow::Borrowed(pipeline);
    for (index, step) in pipeline.steps.iter().enumerate() {
        if step.enabled
            && let PipelineOp::Js(js) = &step.op
            && let Some(path) = &js.file
        {
            js.validate()?;
            let code = pipeline::compile::load_js_file_safely(&step.id, path, Some(root))?;
            resolved.to_mut().steps[index].op = PipelineOp::Js(pipeline::JsOp {
                code: Some(code),
                file: None,
            });
        }
    }
    Ok(resolved)
}

fn has_pipeline_js(global: &PipelineConfig, local: &PipelineConfig) -> bool {
    global
        .steps
        .iter()
        .chain(&local.steps)
        .any(|step| step.enabled && matches!(step.op, PipelineOp::Js(_)))
}

fn compute_script_revision(published: Option<&str>, draft: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"verge-script-state:v1\0");
    match published {
        Some(text) => {
            hasher.update(b"P1:");
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }
        None => hasher.update(b"P0"),
    }
    hasher.update(b"\0");
    match draft {
        Some(text) => {
            hasher.update(b"D1:");
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }
        None => hasher.update(b"D0"),
    }
    hex::encode(hasher.finalize())
}

fn read_optional_script(path: &Path) -> Result<Option<String>, AppError> {
    match read_bounded(path, crate::script::SOURCE_LIMIT) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes).map_err(|_| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("script file {} is not valid UTF-8", path.display()),
                )
            })?;
            Ok(Some(text))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(storage_error(e)),
    }
}

fn write_private_script(path: &Path, source: &str) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        DataPaths::ensure_private_dir(parent).map_err(storage_error)?;
    }
    atomic_write_private(path, source.as_bytes()).map_err(storage_error)
}

fn remove_optional_file(path: &Path) -> Result<(), AppError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(storage_error(e)),
    }
}

impl FileProfileStore {
    fn published_script_path(&self, id: Option<&ProfileId>) -> Result<PathBuf, AppError> {
        let paths = DataPaths::new(&self.root);
        match id {
            Some(id) => {
                self.require_profile(id)?;
                Ok(paths.profile_script_file(id.as_str()))
            }
            None => Ok(paths.global_script_file()),
        }
    }

    fn draft_script_path(&self, id: Option<&ProfileId>) -> Result<PathBuf, AppError> {
        let paths = DataPaths::new(&self.root);
        match id {
            Some(id) => {
                self.require_profile(id)?;
                Ok(paths.profile_script_draft_file(id.as_str()))
            }
            None => Ok(paths.global_script_draft_file()),
        }
    }

    fn compiled_dir(&self, id: &ProfileId) -> PathBuf {
        DataPaths::new(&self.root).compiled_profile_dir(id.as_str())
    }

    /// Loads the orthogonal 3-state script files (`*.js` and optional `*.draft.js`)
    /// along with a CAS `revision` token.
    pub fn load_script_state(&self, id: Option<&ProfileId>) -> Result<ScriptState, AppError> {
        let published = read_optional_script(&self.published_script_path(id)?)?;
        let draft = read_optional_script(&self.draft_script_path(id)?)?;
        let revision = compute_script_revision(published.as_deref(), draft.as_deref());
        Ok(ScriptState {
            published,
            draft,
            revision,
        })
    }

    /// Writes `*.draft.js` (`0600`) without touching the published `*.js` script.
    pub fn save_draft(
        &mut self,
        id: Option<&ProfileId>,
        source: &str,
    ) -> Result<ScriptState, AppError> {
        crate::script::validate_source(source)?;
        let draft_path = self.draft_script_path(id)?;
        write_private_script(&draft_path, source)?;
        self.load_script_state(id)
    }

    /// CAS-checks `expected_revision`, trial-compiles the draft against all affected
    /// profiles, atomically writes `*.js` (`0600`), and removes `*.draft.js` ONLY after
    /// verified publish succeeds.
    pub fn publish_draft(
        &mut self,
        id: Option<&ProfileId>,
        expected_revision: &str,
    ) -> Result<ScriptState, AppError> {
        let current = self.load_script_state(id)?;
        if current.revision != expected_revision {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Script state changed since last read; reload before publishing",
            ));
        }
        let draft = current.draft.ok_or_else(|| {
            AppError::new(
                ErrorCode::InvalidInput,
                "No unpublished script draft to publish",
            )
        })?;
        crate::script::validate_source(&draft)?;
        if draft.trim().is_empty() {
            return Err(AppError::new(ErrorCode::InvalidInput, "Script is empty"));
        }

        let affected: Vec<ProfileId> = match id {
            Some(profile_id) => vec![profile_id.clone()],
            None => self.list().iter().map(|p| p.id.clone()).collect(),
        };
        for profile_id in &affected {
            self.protect_compilation(profile_id)?;
            let source = self.yaml(profile_id)?;
            let profile_merge = self.profile_merge(profile_id);
            let (value, _) = self.compile(
                profile_id,
                &source,
                &self.merge,
                &profile_merge,
                CompileMode::ScriptPreview(id, Some(&draft)),
            )?;
            let _ = self.apply_network(value)?;
        }

        let published_path = self.published_script_path(id)?;
        write_private_script(&published_path, &draft)?;
        let draft_path = self.draft_script_path(id)?;
        remove_optional_file(&draft_path)?;
        self.load_script_state(id)
    }

    /// Restores an exact previously captured `ScriptState` (used for transactional rollback
    /// if downstream offline validation rejects a newly published script).
    pub fn restore_script_state(
        &mut self,
        id: Option<&ProfileId>,
        state: &ScriptState,
    ) -> Result<(), AppError> {
        if let Some(published) = &state.published {
            crate::script::validate_source(published)?;
        }
        if let Some(draft) = &state.draft {
            crate::script::validate_source(draft)?;
        }
        let published_path = self.published_script_path(id)?;
        let draft_path = self.draft_script_path(id)?;
        match &state.published {
            Some(src) => write_private_script(&published_path, src)?,
            None => remove_optional_file(&published_path)?,
        }
        match &state.draft {
            Some(src) => write_private_script(&draft_path, src)?,
            None => remove_optional_file(&draft_path)?,
        }
        Ok(())
    }

    /// Removes `profiles/<id>/script.js`, `profiles/<id>/script.draft.js`, and
    /// `runtime/compiled/<id>/`. Safe to call after removing `<id>` from `profiles.json`.
    pub fn delete_profile_scripts(&mut self, id: &ProfileId) -> Result<(), AppError> {
        let paths = DataPaths::new(&self.root);
        remove_optional_file(&paths.profile_script_file(id.as_str()))?;
        remove_optional_file(&paths.profile_script_draft_file(id.as_str()))?;
        let compiled = paths.compiled_profile_dir(id.as_str());
        match fs::remove_dir_all(&compiled) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(storage_error(e)),
        }
    }

    /// Returns whether the orthogonal published script layer is enabled for `id`
    /// (`None` = global script, `Some(id)` = profile script).
    ///
    /// A script only executes when both its manifest toggle is enabled (or unset with
    /// an existing published `.js` file) AND `*.js` exists on disk. Never runs `.draft.js`.
    pub fn script_enabled(&self, id: Option<&ProfileId>) -> Result<bool, AppError> {
        let state = self.load_script_state(id)?;
        if state.published.is_none() {
            return Ok(false);
        }
        let explicit = match id {
            None => self.manifest.global_script_enabled,
            Some(profile_id) => self
                .manifest
                .profile_script_enabled
                .get(profile_id.as_str())
                .copied(),
        };
        Ok(explicit.unwrap_or(true))
    }

    pub fn script_enabled_override(&self, id: Option<&ProfileId>) -> Option<bool> {
        match id {
            None => self.manifest.global_script_enabled,
            Some(profile_id) => self
                .manifest
                .profile_script_enabled
                .get(profile_id.as_str())
                .copied(),
        }
    }

    /// Toggles the orthogonal script enable switch without modifying or deleting
    /// either `*.js` (published) or `*.draft.js` (draft) on disk.
    ///
    /// Enabling requires an existing published `*.js` file (never silently runs `.draft.js`).
    pub fn set_script_enabled(
        &mut self,
        id: Option<&ProfileId>,
        enabled: bool,
    ) -> Result<(), AppError> {
        if let Some(profile_id) = id {
            self.require_profile(profile_id)?;
        }
        if enabled {
            let state = self.load_script_state(id)?;
            if state.published.is_none() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "No published script to enable; publish a draft first",
                ));
            }
        }
        for profile in self.list() {
            if id.is_none_or(|scope_id| scope_id == &profile.id) {
                self.protect_compilation(&profile.id)?;
            }
        }
        self.set_script_enabled_override(id, Some(enabled))
    }

    pub fn set_script_enabled_override(
        &mut self,
        id: Option<&ProfileId>,
        enabled: Option<bool>,
    ) -> Result<(), AppError> {
        if let Some(profile_id) = id {
            self.require_profile(profile_id)?;
        }
        let previous = match id {
            None => {
                let prev = self.manifest.global_script_enabled;
                self.manifest.global_script_enabled = enabled;
                prev
            }
            Some(profile_id) => {
                let key = profile_id.as_str().to_owned();
                match enabled {
                    Some(flag) => self.manifest.profile_script_enabled.insert(key, flag),
                    None => self.manifest.profile_script_enabled.remove(&key),
                }
            }
        };
        if let Err(error) = self.save_manifest() {
            match id {
                None => self.manifest.global_script_enabled = previous,
                Some(profile_id) => {
                    let key = profile_id.as_str().to_owned();
                    match previous {
                        Some(prev) => {
                            self.manifest.profile_script_enabled.insert(key, prev);
                        }
                        None => {
                            self.manifest.profile_script_enabled.remove(&key);
                        }
                    }
                }
            }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn effective_published_script(
        &self,
        id: Option<&ProfileId>,
    ) -> Result<Option<String>, AppError> {
        if !self.script_enabled(id)? {
            return Ok(None);
        }
        Ok(self.load_script_state(id)?.published)
    }

    pub fn script(&self, id: Option<&ProfileId>) -> Result<ProfileScript, AppError> {
        let state = self.load_script_state(id)?;
        let active = if self.script_enabled(id)? {
            state.published.clone()
        } else {
            None
        };
        let has_draft = state.draft.is_some();
        let draft = state.editor_source().unwrap_or_default().to_owned();
        Ok(ProfileScript {
            draft,
            active,
            published: state.published,
            has_draft,
            revision: state.revision,
        })
    }

    pub fn set_script(
        &mut self,
        id: Option<&ProfileId>,
        script: &ProfileScript,
    ) -> Result<(), AppError> {
        crate::script::validate_source(&script.draft)?;
        if let Some(active) = &script.active {
            crate::script::validate_source(active)?;
        }
        let current_effective = self.effective_published_script(id)?;
        if current_effective != script.active {
            for profile in self.list() {
                if id.is_none_or(|scope_id| scope_id == &profile.id) {
                    self.protect_compilation(&profile.id)?;
                }
            }
        }
        let published_path = self.published_script_path(id)?;
        let draft_path = self.draft_script_path(id)?;
        match &script.active {
            Some(active) => {
                write_private_script(&published_path, active)?;
                if script.draft != *active {
                    write_private_script(&draft_path, &script.draft)?;
                } else {
                    remove_optional_file(&draft_path)?;
                }
                self.set_script_enabled_override(id, Some(true))?;
            }
            None => {
                // Orthogonal 3-state semantics: disabling keeps any published `*.js`
                // and any unpublished `*.draft.js` intact on disk while turning off execution.
                let existing = self.load_script_state(id)?;
                if script.draft.is_empty() && existing.published.is_none() {
                    remove_optional_file(&draft_path)?;
                } else if existing.published.as_deref() != Some(script.draft.as_str()) {
                    write_private_script(&draft_path, &script.draft)?;
                }
                self.set_script_enabled_override(id, Some(false))?;
            }
        }
        Ok(())
    }

    pub fn save_script_draft(
        &mut self,
        id: Option<&ProfileId>,
        draft: String,
    ) -> Result<ProfileScript, AppError> {
        let _ = self.save_draft(id, &draft)?;
        self.script(id)
    }

    pub fn preview_script(
        &self,
        scope: Option<&ProfileId>,
        id: &ProfileId,
        draft: &str,
    ) -> Result<ScriptPreview, AppError> {
        self.preview_script_state(scope, id, Some(draft))
    }

    pub(crate) fn preview_script_state(
        &self,
        scope: Option<&ProfileId>,
        id: &ProfileId,
        draft: Option<&str>,
    ) -> Result<ScriptPreview, AppError> {
        if let Some(scope) = scope {
            self.require_profile(scope)?;
            if scope != id {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Preview must use the script's profile",
                ));
            }
        }
        let profile_merge = self.profile_merge(id);
        let (value, logs) = self.compile(
            id,
            &self.yaml(id)?,
            &self.merge,
            &profile_merge,
            CompileMode::ScriptPreview(scope, draft),
        )?;
        let yaml = serde_yaml::to_string(&self.apply_network(value)?).map_err(storage_error)?;
        Ok(ScriptPreview { yaml, logs })
    }

    /// Ephemeral effective value computation that never writes to or evicts production
    /// script compilation caches on disk.
    pub(crate) fn effective_value_ephemeral(
        &self,
        id: &ProfileId,
    ) -> Result<serde_yaml::Value, AppError> {
        let source = self.yaml(id)?;
        let profile_merge = self.profile_merge(id);
        self.apply_network(
            self.compile_ephemeral(id, &source, &self.merge, &profile_merge, None)?
                .0,
        )
    }

    /// Ephemeral script compilation that reuses existing cache entries when present
    /// but never writes or evicts any file in `runtime/compiled/`.
    pub(super) fn compile_ephemeral(
        &self,
        id: &ProfileId,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        override_script: Option<(Option<&ProfileId>, Option<&str>)>,
    ) -> Result<(serde_yaml::Value, Vec<String>), AppError> {
        let (value, logs, _warnings) = self.compile_ephemeral_with_warnings(
            id,
            source,
            global_merge,
            profile_merge,
            override_script,
        )?;
        Ok((value, logs))
    }

    pub(super) fn compile_ephemeral_with_warnings(
        &self,
        id: &ProfileId,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        override_script: Option<(Option<&ProfileId>, Option<&str>)>,
    ) -> Result<
        (
            serde_yaml::Value,
            Vec<String>,
            Vec<pipeline::PipelineWarning>,
        ),
        AppError,
    > {
        self.compile_ephemeral_with_warnings_inner(
            id,
            source,
            global_merge,
            profile_merge,
            override_script,
            false,
        )
    }

    fn script_compilation_cache_hash(
        &self,
        profile_name: &str,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        scripts: &[String],
    ) -> Result<String, AppError> {
        let mut referenced_sub_ids = std::collections::BTreeSet::new();
        let mut referenced_manual = BTreeMap::new();
        for (_, _, enabled, node_id) in pipeline::referenced_node_ids(global_merge)
            .into_iter()
            .chain(pipeline::referenced_node_ids(profile_merge))
        {
            if !enabled {
                continue;
            }
            if let Some(node) = self.nodes.get(&node_id) {
                referenced_manual.insert(node_id, (node.effective_name(), &node.proxy));
            } else {
                referenced_sub_ids.insert(node_id);
            }
        }
        let referenced_sub_nodes: BTreeMap<String, Option<(String, String)>> = if referenced_sub_ids
            .is_empty()
        {
            BTreeMap::new()
        } else {
            let mut index = SubscriptionNodeIndex::build(self);
            let mut resolved_map = BTreeMap::new();
            for node_id in referenced_sub_ids {
                let resolved = match index.resolve(self, &node_id) {
                    Some((profile_id, _, proxy)) => {
                        let proxy_yaml = serde_yaml::to_string(&proxy).map_err(storage_error)?;
                        Some((profile_id, proxy_yaml))
                    }
                    None => None,
                };
                resolved_map.insert(node_id, resolved);
            }
            resolved_map
        };

        let mut hasher = Sha256::new();
        hasher.update(SCRIPT_CACHE_VERSION);
        serde_json::to_writer(
            Sha256Writer(&mut hasher),
            &(
                profile_name,
                source,
                global_merge,
                profile_merge,
                scripts,
                &referenced_manual,
                &referenced_sub_nodes,
            ),
        )
        .map_err(storage_error)?;
        Ok(hex::encode(hasher.finalize()))
    }

    pub(super) fn compile_ephemeral_with_warnings_inner(
        &self,
        id: &ProfileId,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        override_script: Option<(Option<&ProfileId>, Option<&str>)>,
        redact_js_input: bool,
    ) -> Result<
        (
            serde_yaml::Value,
            Vec<String>,
            Vec<pipeline::PipelineWarning>,
        ),
        AppError,
    > {
        let profile = &self.manifest.profiles[self.profile_index(id)?];
        let mut scripts = Vec::new();
        for scope in [None, Some(id)] {
            let active = match override_script {
                Some((target, draft)) if scope == target => draft.map(str::to_owned),
                _ => self.effective_published_script(scope)?,
            };
            if let Some(script_src) = active {
                scripts.push(script_src);
            }
        }
        let paths = self.paths();
        let global_merge = resolve_script_files(global_merge, &paths.profiles_dir())?;
        let profile_merge = resolve_script_files(profile_merge, &paths.profile_dir(id.as_str()))?;
        if !redact_js_input
            && (!scripts.is_empty() || has_pipeline_js(&global_merge, &profile_merge))
        {
            let hash = self.script_compilation_cache_hash(
                &profile.name,
                source,
                &global_merge,
                &profile_merge,
                &scripts,
            )?;
            let directory = self.compiled_dir(id);
            let cached = fs::read(directory.join(format!("{hash}.json"))).or_else(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    fs::read(directory.join(format!("{hash}.preview")))
                } else {
                    Err(e)
                }
            });
            match cached {
                Ok(bytes) => {
                    let cached: CachedScriptCompilation =
                        serde_json::from_slice(&bytes).map_err(storage_error)?;
                    let mut logs = cached.pipeline_logs;
                    logs.extend(cached.logs);
                    return Ok((
                        serde_yaml::from_str(&cached.yaml).map_err(storage_error)?,
                        logs,
                        cached.warnings,
                    ));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(storage_error(e)),
            }
        }
        let parsed: serde_yaml::Value = serde_yaml::from_str(source).map_err(storage_error)?;
        let (value, mut pipeline_logs, warnings) = self.apply_global_and_profile_pipelines(
            id,
            &profile.name,
            &parsed,
            &global_merge,
            &profile_merge,
            redact_js_input,
        )?;
        if scripts.is_empty() {
            return Ok((value, pipeline_logs, warnings));
        }
        let script_input = if redact_js_input {
            redact_yaml_value(&value)
        } else {
            value
        };
        let result = crate::script::transform(id, &profile.name, &script_input, scripts).map_err(
            |error| {
                if redact_js_input {
                    error
                } else {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        "Profile script failed. Open the script editor and preview it for details.",
                    )
                }
            },
        )?;
        pipeline_logs.extend(result.logs);
        Ok((
            serde_yaml::from_str(&result.yaml).map_err(storage_error)?,
            pipeline_logs,
            warnings,
        ))
    }

    /// Read-only MCP script preview: scrubs all credentials from the merged configuration
    /// BEFORE running Boa so an untrusted read-only candidate script can never exfiltrate
    /// real node passwords, UUIDs, keys, or subscription URLs via `console.log` or errors,
    /// and performs zero disk/cache writes.
    pub(crate) fn preview_script_state_redacted_ephemeral(
        &self,
        scope: Option<&ProfileId>,
        id: &ProfileId,
        draft: Option<&str>,
    ) -> Result<ScriptPreview, AppError> {
        if let Some(scope) = scope {
            self.require_profile(scope)?;
            if scope != id {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Preview must use the script's profile",
                ));
            }
        }
        let profile = &self.manifest.profiles[self.profile_index(id)?];
        let source = self.yaml(id)?;
        let parsed: serde_yaml::Value = serde_yaml::from_str(&source).map_err(storage_error)?;
        let profile_merge = self.profile_merge(id);
        let (merged, mut logs, _) = self.apply_global_and_profile_pipelines(
            id,
            &profile.name,
            &parsed,
            &self.merge,
            &profile_merge,
            true,
        )?;
        let mut current = redact_yaml_value(&merged);
        for layer_scope in [None, Some(id)] {
            let script_src = if layer_scope == scope {
                draft.map(str::to_owned)
            } else {
                self.effective_published_script(layer_scope)?
            };
            if let Some(script_src) = script_src {
                // Ensure each script layer only ever receives a fully redacted input object.
                current = redact_yaml_value(&current);
                let step = crate::script::transform(id, &profile.name, &current, vec![script_src])?;
                current = serde_yaml::from_str(&step.yaml).map_err(storage_error)?;
                logs.extend(step.logs);
            }
        }
        let yaml = serde_yaml::to_string(&self.apply_network(current)?).map_err(storage_error)?;
        Ok(ScriptPreview { yaml, logs })
    }

    pub(crate) fn tray_metadata(
        &self,
        cache: &mut TrayMetadataCache,
    ) -> Result<std::sync::Arc<ProxySnapshotMetadata>, AppError> {
        let previous = cache.take();
        let Some(id) = self.selected() else {
            return Ok(Default::default());
        };
        // Pipelines can read other profiles' nodes and external scripts.
        let empty = PipelineConfig::default();
        let local = self.profile_merges.get(id.as_str()).unwrap_or(&empty);
        if !self.merge.steps.is_empty()
            || !local.steps.is_empty()
            || self.script_enabled(None)?
            || self.script_enabled(Some(id))?
        {
            return self.proxy_snapshot_metadata().map(Into::into);
        }
        let source = self.yaml(id)?;
        let mut digest = Sha256::new();
        serde_json::to_writer(Sha256Writer(&mut digest), &(id, &self.network))
            .map_err(storage_error)?;
        digest.update(source.as_bytes());
        let key: [u8; 32] = digest.finalize().into();
        let metadata = match previous {
            Some((old, value)) if old == key => value,
            _ => {
                let name = &self.manifest.profiles[self.profile_index(id)?].name;
                let (value, _) = self.compile_static(id, name, &source, &self.merge, local)?;
                Self::metadata_from_value(self.apply_network(value)?).into()
            }
        };
        *cache = Some((key, metadata.clone()));
        Ok(metadata)
    }

    fn compile_static(
        &self,
        id: &ProfileId,
        profile_name: &str,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
    ) -> Result<(serde_yaml::Value, Vec<String>), AppError> {
        let parsed = serde_yaml::from_str(source).map_err(storage_error)?;
        let (value, logs, _) = self.apply_global_and_profile_pipelines(
            id,
            profile_name,
            &parsed,
            global_merge,
            profile_merge,
            false,
        )?;
        Ok((value, logs))
    }

    /// A content-addressed, private artifact makes validation, apply, getters and
    /// rollback reuse the exact same JS result, including across daemon restarts.
    pub(super) fn compile(
        &self,
        id: &ProfileId,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        mode: CompileMode<'_>,
    ) -> Result<(serde_yaml::Value, Vec<String>), AppError> {
        let profile_name = &self.manifest.profiles[self.profile_index(id)?].name;
        self.compile_with_name(id, profile_name, source, global_merge, profile_merge, mode)
    }

    pub(super) fn compile_with_name(
        &self,
        id: &ProfileId,
        profile_name: &str,
        source: &str,
        global_merge: &PipelineConfig,
        profile_merge: &PipelineConfig,
        mode: CompileMode<'_>,
    ) -> Result<(serde_yaml::Value, Vec<String>), AppError> {
        let mut scripts = Vec::new();
        for scope in [None, Some(id)] {
            let active = match mode {
                CompileMode::ScriptPreview(target, source) if scope == target => {
                    source.map(str::to_owned)
                }
                _ => self.effective_published_script(scope)?,
            };
            if let Some(source) = active {
                scripts.push(source);
            }
        }
        if scripts.is_empty() && !has_pipeline_js(global_merge, profile_merge) {
            return self.compile_static(id, profile_name, source, global_merge, profile_merge);
        }

        let paths = self.paths();
        let global_merge = resolve_script_files(global_merge, &paths.profiles_dir())?;
        let profile_merge = resolve_script_files(profile_merge, &paths.profile_dir(id.as_str()))?;
        let hash = self.script_compilation_cache_hash(
            profile_name,
            source,
            &global_merge,
            &profile_merge,
            &scripts,
        )?;
        let directory = self.compiled_dir(id);
        let preview = !matches!(mode, CompileMode::Runtime);
        let extension = if preview { "preview" } else { "json" };

        // An enabled version reuses the preview artifact when inputs still match,
        // skipping YAML parsing and both pipeline/script Boa executions on cache hit.
        let path = directory.join(format!("{hash}.{extension}"));
        let other_extension = if preview { "json" } else { "preview" };
        let read_cache = |path: &Path| match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(storage_error(e)),
        };
        let mut cached = read_cache(&path)?;
        let needs_write = cached.is_none();
        if needs_write {
            cached = read_cache(&directory.join(format!("{hash}.{other_extension}")))?;
        }

        let (result, cached_raw_bytes) = match cached {
            Some(bytes) => {
                let parsed_cache: CachedScriptCompilation =
                    serde_json::from_slice(&bytes).map_err(storage_error)?;
                (parsed_cache, Some(bytes))
            }
            None => {
                let parsed: serde_yaml::Value =
                    serde_yaml::from_str(source).map_err(storage_error)?;
                let (value, pipeline_logs, warnings) = self.apply_global_and_profile_pipelines(
                    id,
                    profile_name,
                    &parsed,
                    &global_merge,
                    &profile_merge,
                    false,
                )?;
                let (yaml, logs) = if scripts.is_empty() {
                    (
                        serde_yaml::to_string(&value).map_err(storage_error)?,
                        Vec::new(),
                    )
                } else {
                    let result = crate::script::transform(id, profile_name, &value, scripts)
                        .map_err(|error| {
                            if matches!(mode, CompileMode::ScriptPreview(..)) {
                                error
                            } else {
                                AppError::new(
                                    ErrorCode::ValidationFailed,
                                    "Profile script failed. Open the script editor and preview it for details.",
                                )
                            }
                        })?;
                    (result.yaml, result.logs)
                };
                let compiled = CachedScriptCompilation {
                    yaml,
                    logs,
                    pipeline_logs,
                    warnings,
                };
                (compiled, None)
            }
        };

        if needs_write {
            DataPaths::ensure_private_dir(&directory).map_err(storage_error)?;
            let serialized = match cached_raw_bytes {
                Some(bytes) => bytes,
                None => serde_json::to_vec(&result).map_err(storage_error)?,
            };
            atomic_write_private(&path, &serialized).map_err(storage_error)?;
            // Preview churn cannot evict enabled artifacts needed by getters or rollback.
            let protected = fs::read_to_string(directory.join("protected")).unwrap_or_default();
            let mut entries = fs::read_dir(&directory)
                .map_err(storage_error)?
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|e| e == extension))
                .filter(|e| e.file_name().to_string_lossy() != format!("{protected}.json"))
                .collect::<Vec<_>>();
            entries.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
            let excess = entries.len().saturating_sub(if preview { 2 } else { 4 });
            for entry in entries.into_iter().take(excess) {
                let _ = fs::remove_file(entry.path());
            }
        }
        let mut logs = result.pipeline_logs;
        logs.extend(result.logs);
        Ok((
            serde_yaml::from_str(&result.yaml).map_err(storage_error)?,
            logs,
        ))
    }

    /// Pin the old input's artifact before a transaction, including validation-only
    /// attempts. Failed candidates must never evict the last working JS result.
    pub(super) fn protect_compilation(&self, id: &ProfileId) -> Result<(), AppError> {
        let profile = &self.manifest.profiles[self.profile_index(id)?];
        let scripts: Vec<_> = [
            self.effective_published_script(None)?,
            self.effective_published_script(Some(id))?,
        ]
        .into_iter()
        .flatten()
        .collect();
        let profile_merge = self.profile_merge(id);
        if scripts.is_empty() && !has_pipeline_js(&self.merge, &profile_merge) {
            return Ok(());
        }
        let source = self.yaml(id)?;
        // A missing hook must not prevent saving a corrected pipeline.
        let paths = self.paths();
        let (Ok(global), Ok(local)) = (
            resolve_script_files(&self.merge, &paths.profiles_dir()),
            resolve_script_files(&profile_merge, &paths.profile_dir(id.as_str())),
        ) else {
            return Ok(());
        };
        let hash =
            self.script_compilation_cache_hash(&profile.name, &source, &global, &local, &scripts)?;
        let directory = self.compiled_dir(id);
        // Do not replace a last-good pin with an uncompiled, failed version.
        if directory.join(format!("{hash}.json")).is_file() {
            atomic_write_private(&directory.join("protected"), hash.as_bytes())
                .map_err(storage_error)?;
        }
        Ok(())
    }

    pub fn update_details(
        &mut self,
        id: &ProfileId,
        name: String,
        source: ProfileSource,
        policy: UpdatePolicy,
        user_agent: Option<String>,
        now: i64,
    ) -> Result<(), AppError> {
        let index = self.profile_index(id)?;
        let previous = self.manifest.profiles[index].clone();
        if std::mem::discriminant(&previous.source) != std::mem::discriminant(&source) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Profile source type cannot be changed",
            ));
        }
        if !matches!(source, ProfileSource::Remote { .. })
            && (!matches!(policy, UpdatePolicy::Manual) || user_agent.is_some())
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Only remote profiles can have subscription settings",
            ));
        }
        if user_agent
            .as_ref()
            .is_some_and(|ua| ua.contains(['\r', '\n']))
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "User-Agent must be a single line",
            ));
        }
        // A details dialog opened before regeneration may still carry the old recipe.
        let source = if previous.is_composed() {
            previous.source.clone()
        } else {
            source
        };
        let mut profile = Profile::new(id.clone(), name.trim(), source, policy, now, user_agent)?;
        profile.updated_at = previous.updated_at;
        if profile.source == previous.source {
            profile.subscription = previous.subscription;
        }
        self.protect_compilation(id)?;
        self.manifest.profiles[index] = profile;
        if let Err(e) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(e);
        }
        Ok(())
    }

    pub fn restore_profile_details(&mut self, profile: Profile) -> Result<(), AppError> {
        let index = self.profile_index(&profile.id)?;
        let previous = std::mem::replace(&mut self.manifest.profiles[index], profile);
        if let Err(e) = self.save_manifest() {
            self.manifest.profiles[index] = previous;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::TestDir;
    use super::*;

    #[test]
    fn preview_cache_survives_drafts_and_reuses_exact_enabled_result() {
        let directory = TestDir::new("script-cache");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("test").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Test",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let source = "function main(c){c.random=Math.random();return c}";
        let preview = store.preview_script(Some(&id), &id, source).unwrap();
        store
            .set_script(
                Some(&id),
                &ProfileScript {
                    draft: source.into(),
                    active: Some(source.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let applied = store.merged_yaml(&id).unwrap();
        assert_eq!(applied, preview.yaml);
        for i in 0..7 {
            store
                .preview_script(
                    Some(&id),
                    &id,
                    &format!("function main(c){{c.test={i};return c}}"),
                )
                .unwrap();
        }
        assert_eq!(store.merged_yaml(&id).unwrap(), applied);
        let mut reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.merged_yaml(&id).unwrap(), applied);
        reopened
            .save_script_draft(Some(&id), "broken draft".into())
            .unwrap();
        assert_eq!(reopened.merged_yaml(&id).unwrap(), applied);
        assert_eq!(reopened.yaml(&id).unwrap(), "mode: rule\n");
    }

    #[test]
    fn merge_previews_preserve_runtime_cache_and_reuse_the_accepted_preview() {
        let directory = TestDir::new("merge-script-preview-cache");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let paths = DataPaths::new(&directory.0);
        let id = ProfileId::parse("test").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Test",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let source = "function main(c){c.random=Math.random();return c}";
        store
            .set_script(
                Some(&id),
                &ProfileScript {
                    draft: source.into(),
                    active: Some(source.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // Initial activation has no older compilation to pin.
        let applied = store.merged_yaml(&id).unwrap();
        let runtime = store
            .materialize_runtime(&id, "127.0.0.1:9090".parse().unwrap(), "test")
            .unwrap();
        let runtime_bytes = fs::read(&runtime).unwrap();
        let mut last = (String::new(), String::new());
        for i in 0..8 {
            let merge = format!("probe: {i}\n");
            last = (merge.clone(), store.preview_merge(&id, &merge).unwrap());
        }
        assert_eq!(store.merged_yaml(&id).unwrap(), applied);
        assert_eq!(fs::read(&runtime).unwrap(), runtime_bytes);
        let count = |extension| {
            fs::read_dir(paths.compiled_profile_dir("test"))
                .unwrap()
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|value| value == extension)
                })
                .count()
        };
        assert_eq!(count("json"), 1);
        assert_eq!(count("preview"), 2);
        let mut reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.merged_yaml(&id).unwrap(), applied);
        reopened.set_merge_yaml(&last.0).unwrap();
        assert_eq!(reopened.merged_yaml(&id).unwrap(), last.1);
    }

    #[test]
    fn script_pipeline_orders_merge_global_profile_and_network() {
        let directory = TestDir::new("script-order");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("test").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Test",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        store.set_merge_yaml("stage: merge\n").unwrap();
        let global = "function main(c){c.stage+='-global';return c}";
        let profile = "function main(c){c.stage+='-profile';c['mixed-port']=1;return c}";
        for (scope, source) in [(None, global), (Some(&id), profile)] {
            store
                .set_script(
                    scope,
                    &ProfileScript {
                        draft: source.into(),
                        active: Some(source.into()),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let network = crate::domain::CoreNetworkSettings {
            mixed_port: 7898,
            ..Default::default()
        };
        store.set_network_override(Some(network)).unwrap();
        let result: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(result["stage"].as_str(), Some("merge-global-profile"));
        assert_eq!(result["mixed-port"].as_u64(), Some(7898));
    }

    #[test]
    fn three_state_pure_js_draft_cas_publish_and_cleanup() {
        let directory = TestDir::new("script-three-state");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let paths = DataPaths::new(&directory.0);
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Daily",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();

        // 1. Initial absent state: no files on disk.
        let initial = store.load_script_state(Some(&id)).unwrap();
        assert_eq!(initial.published, None);
        assert_eq!(initial.draft, None);
        assert_eq!(initial.editor_source(), None);
        assert!(!paths.profile_script_file("daily").exists());
        assert!(!paths.profile_script_draft_file("daily").exists());

        // 2. Empty `.draft.js` is distinct from absent `.draft.js` (different state and revision).
        let empty_draft = store.save_draft(Some(&id), "").unwrap();
        assert_eq!(empty_draft.published, None);
        assert_eq!(empty_draft.draft.as_deref(), Some(""));
        assert_eq!(empty_draft.editor_source(), Some(""));
        assert_ne!(empty_draft.revision, initial.revision);
        assert!(paths.profile_script_draft_file("daily").is_file());
        assert!(!paths.profile_script_file("daily").exists());

        // 3. Save a valid draft and publish with CAS check.
        let v1 = "function main(c){c.tag='v1';return c}";
        let saved_v1 = store.save_draft(Some(&id), v1).unwrap();
        assert_eq!(saved_v1.published, None);
        assert_eq!(saved_v1.draft.as_deref(), Some(v1));
        assert_eq!(
            store
                .publish_draft(Some(&id), "stale-revision")
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        assert!(!paths.profile_script_file("daily").exists());
        assert!(paths.profile_script_draft_file("daily").is_file());

        let published_v1 = store.publish_draft(Some(&id), &saved_v1.revision).unwrap();
        assert_eq!(published_v1.published.as_deref(), Some(v1));
        assert_eq!(published_v1.draft, None);
        assert_eq!(published_v1.editor_source(), Some(v1));
        assert!(paths.profile_script_file("daily").is_file());
        assert!(!paths.profile_script_draft_file("daily").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(paths.profile_script_file("daily"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }

        // 4. Saving a broken draft never touches published `.js`, and failed publish keeps both intact.
        let broken = "function main(c){ throw new Error('boom'); }";
        let saved_broken = store.save_draft(Some(&id), broken).unwrap();
        assert_eq!(saved_broken.published.as_deref(), Some(v1));
        assert_eq!(saved_broken.draft.as_deref(), Some(broken));
        assert!(
            store
                .publish_draft(Some(&id), &saved_broken.revision)
                .is_err()
        );
        let after_failed_publish = store.load_script_state(Some(&id)).unwrap();
        assert_eq!(after_failed_publish.published.as_deref(), Some(v1));
        assert_eq!(after_failed_publish.draft.as_deref(), Some(broken));
        assert!(paths.profile_script_file("daily").is_file());
        assert!(paths.profile_script_draft_file("daily").is_file());

        // 5. Global scripts live at `profiles/global-script*.js` and survive profile deletion.
        let global_src = "function main(c){c.global=true;return c}";
        let global_draft = store.save_draft(None, global_src).unwrap();
        let _ = store.publish_draft(None, &global_draft.revision).unwrap();
        assert!(paths.global_script_file().is_file());
        assert!(!paths.global_script_draft_file().exists());

        // 6. `delete_profile_scripts` removes `<id>/script*.js` and `runtime/compiled/<id>/`.
        let _ = store.merged_yaml(&id).unwrap();
        assert!(paths.compiled_profile_dir("daily").is_dir());
        store.delete_profile_scripts(&id).unwrap();
        assert!(!paths.profile_script_file("daily").exists());
        assert!(!paths.profile_script_draft_file("daily").exists());
        assert!(!paths.compiled_profile_dir("daily").exists());
        assert!(paths.global_script_file().is_file());
    }

    #[test]
    fn pipeline_js_file_change_invalidates_independent_script_cache() {
        let directory = TestDir::new("pipeline-js-file-cache");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let paths = DataPaths::new(&directory.0);
        let id = ProfileId::parse("main").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();

        let global_js = paths.profiles_dir().join("global-hook.js");
        let profile_js = paths.profile_dir("main").join("profile-hook.js");
        fs::write(&global_js, "function main(c){c.global_ver='g1';return c}").unwrap();
        fs::write(&profile_js, "function main(c){c.profile_ver='p1';return c}").unwrap();

        store
            .set_merge_yaml(
                "version: 1\nsteps:\n  - id: g-js\n    name: Global JS\n    op: js\n    with:\n      file: global-hook.js\n",
            )
            .unwrap();
        store
            .set_profile_merge_yaml(
                &id,
                "version: 1\nsteps:\n  - id: p-js\n    name: Profile JS\n    op: js\n    with:\n      file: profile-hook.js\n",
            )
            .unwrap();

        let independent =
            "function main(c){c.from_script=true;c.script_rand=Math.random();return c}";
        store
            .set_script(
                Some(&id),
                &ProfileScript {
                    draft: independent.into(),
                    active: Some(independent.into()),
                    ..Default::default()
                },
            )
            .unwrap();

        let first_yaml = store.merged_yaml(&id).unwrap();
        let first_doc: serde_yaml::Value = serde_yaml::from_str(&first_yaml).unwrap();
        assert_eq!(first_doc["global_ver"].as_str(), Some("g1"));
        assert_eq!(first_doc["profile_ver"].as_str(), Some("p1"));
        assert_eq!(first_doc["from_script"].as_bool(), Some(true));
        // Unchanged inputs hit the compilation cache and preserve the exact same random value.
        assert_eq!(store.merged_yaml(&id).unwrap(), first_yaml);
        assert_eq!(store.effective_value_ephemeral(&id).unwrap(), first_doc);

        // Editing global pipeline `with.file` on disk MUST invalidate the cache.
        fs::write(&global_js, "function main(c){c.global_ver='g2';return c}").unwrap();
        let second_yaml = store.merged_yaml(&id).unwrap();
        let second_doc: serde_yaml::Value = serde_yaml::from_str(&second_yaml).unwrap();
        assert_eq!(second_doc["global_ver"].as_str(), Some("g2"));
        assert_eq!(second_doc["profile_ver"].as_str(), Some("p1"));
        assert_eq!(store.effective_value_ephemeral(&id).unwrap(), second_doc);

        // Editing profile pipeline `with.file` on disk MUST invalidate the cache as well.
        fs::write(&profile_js, "function main(c){c.profile_ver='p2';return c}").unwrap();
        let third_yaml = store.merged_yaml(&id).unwrap();
        let third_doc: serde_yaml::Value = serde_yaml::from_str(&third_yaml).unwrap();
        assert_eq!(third_doc["global_ver"].as_str(), Some("g2"));
        assert_eq!(third_doc["profile_ver"].as_str(), Some("p2"));
        assert_eq!(store.effective_value_ephemeral(&id).unwrap(), third_doc);
    }

    #[test]
    fn referenced_subscription_node_change_invalidates_script_compilation_cache() {
        let directory = TestDir::new("sub-node-script-cache");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let sub_id = ProfileId::parse("airport").unwrap();
        let main_id = ProfileId::parse("main").unwrap();

        store
            .import(
                Profile::new(
                    sub_id.clone(),
                    "Airport",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "proxies:\n  - name: JP-V1\n    type: socks5\n    server: 198.51.100.7\n    port: 1080\n    password: p1\n",
            )
            .unwrap();
        let jp_node_id = store.subscription_nodes(Some(&sub_id)).unwrap()[0]
            .node_id
            .clone();

        store
            .import(
                Profile::new(
                    main_id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxies: []\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\n",
            )
            .unwrap();
        store
            .set_profile_merge_yaml(
                &main_id,
                &format!(
                    "version: 1\nsteps:\n  - id: inject-jp\n    name: Inject JP\n    op: proxy-node\n    with:\n      target:\n        node-id: '{jp_node_id}'\n      groups: [PROXY]\n"
                ),
            )
            .unwrap();
        let script_src = "function main(c){c.tagged=true;return c}";
        store
            .set_script(
                Some(&main_id),
                &ProfileScript {
                    draft: script_src.into(),
                    active: Some(script_src.into()),
                    ..Default::default()
                },
            )
            .unwrap();

        let first = store.merged_yaml(&main_id).unwrap();
        assert!(first.contains("JP-V1"));

        // Unique rename preserves `jp_node_id` while changing the node's name -> must invalidate script cache.
        store
            .replace_yaml(
                &sub_id,
                "proxies:\n  - name: JP-V2\n    type: socks5\n    server: 198.51.100.7\n    port: 1080\n    password: p1\n",
                200,
            )
            .unwrap();
        assert_eq!(
            store.subscription_nodes(Some(&sub_id)).unwrap()[0].node_id,
            jp_node_id
        );
        let second = store.merged_yaml(&main_id).unwrap();
        assert!(second.contains("JP-V2"));
        assert!(!second.contains("JP-V1"));
    }
}
