//! An isolated copy of the normal compiler inputs, used by diagnostic workers.
use super::*;
use sha2::{Digest, Sha256};

pub(crate) fn read_bounded(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > limit as u64 {
        return Err(io::Error::other("AI preview file exceeds byte limit"));
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(io::Error::other("AI preview file exceeds byte limit"));
    }
    Ok(data)
}

pub struct ConfigPreview {
    pub store: FileProfileStore,
    pub baseline: String,
}

impl Drop for ConfigPreview {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.store.root);
    }
}

impl FileProfileStore {
    fn preview_files(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            PathBuf::from("profiles/profiles.json"),
            PathBuf::from("profiles/nodes.json"),
            PathBuf::from("profiles/global-pipeline.yaml"),
            PathBuf::from("profiles/global-script.js"),
            PathBuf::from("profiles/global-script.draft.js"),
            PathBuf::from("config/settings-network.json"),
        ];
        for profile in self.list() {
            let dir = PathBuf::from("profiles").join(profile.id.as_str());
            paths.push(dir.join("source.yaml"));
            paths.push(dir.join("lock.json"));
            if profile.is_composed() {
                paths.push(dir.join("composed.yaml"));
            }
            paths.push(dir.join("pipeline.yaml"));
            paths.push(dir.join("script.js"));
            paths.push(dir.join("script.draft.js"));
        }
        paths
    }

    /// Includes persisted inputs and in-memory settings. Never exposed to the model.
    pub fn preview_digest(&self) -> Result<String, AppError> {
        let mut hash = Sha256::new();
        hash.update(
            serde_json::to_vec(&(
                &self.manifest,
                self.nodes.snapshot_file(),
                &self.merge,
                &self.merge_draft,
                &self.merge_raw,
                &self.profile_merges,
                &self.profile_merge_drafts,
                &self.profile_merge_raws,
                &self.network,
                &self.internal_socket,
                self.runtime_tun,
                &self.tun_device,
                self.dev_mode,
            ))
            .map_err(storage_error)?,
        );
        let mut bytes = 0;
        for path in self.preview_files() {
            hash.update(path.to_string_lossy().as_bytes());
            match read_bounded(&self.root.join(path), 16 * 1024 * 1024 - bytes) {
                Ok(data) => {
                    bytes += data.len();
                    if bytes > 16 * 1024 * 1024 {
                        return Err(storage_error("AI preview inputs exceed 16 MiB"));
                    }
                    hash.update((data.len() as u64).to_le_bytes());
                    hash.update(data);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => hash.update(b"missing"),
                Err(e) => return Err(storage_error(e)),
            }
        }
        Ok(hex::encode(hash.finalize()))
    }

    pub fn isolated_preview(&self, root: PathBuf) -> Result<ConfigPreview, AppError> {
        if self.list().len() > 16 {
            return Err(storage_error("AI preview supports at most 16 profiles"));
        }
        let baseline = self.preview_digest()?;
        let mut store = self.clone();
        store.root = root;
        let preview_paths_init = store.paths();
        store.nodes.rebind_paths(&preview_paths_init);
        store.metrics.rebind_paths(&preview_paths_init);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&store.root)
                .map_err(storage_error)?;
        }
        #[cfg(not(unix))]
        {
            fs::DirBuilder::new()
                .create(&store.root)
                .map_err(storage_error)?;
        }
        let preview = ConfigPreview { store, baseline };
        let mut total = 0;
        for path in self.preview_files() {
            match read_bounded(&self.root.join(&path), 16 * 1024 * 1024 - total) {
                Ok(bytes) => {
                    total += bytes.len();
                    let target = preview.store.root.join(path);
                    fs::create_dir_all(target.parent().unwrap()).map_err(storage_error)?;
                    atomic_write_private(&target, &bytes).map_err(storage_error)?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(storage_error(e)),
            }
        }
        let preview_paths = preview.store.paths();
        for dir in [
            preview_paths.config_dir(),
            preview_paths.profiles_dir(),
            preview_paths.compiled_dir(),
        ] {
            DataPaths::ensure_private_dir(&dir).map_err(storage_error)?;
        }
        // Reuse prior random/deterministic script output when inputs have not changed.
        preview.store.copy_compilation_cache_from(self)?;
        if preview.store.preview_digest()? != preview.baseline
            || self.preview_digest()? != preview.baseline
        {
            return Err(storage_error("Configuration changed during preview"));
        }
        Ok(preview)
    }

    pub(crate) fn runtime_config_path(&self) -> PathBuf {
        self.paths().runtime_config_yaml()
    }

    pub(crate) fn runtime_bytes(&self) -> Result<Vec<u8>, AppError> {
        read_bounded(&self.runtime_config_path(), 16 * 1024 * 1024).map_err(storage_error)
    }

    /// 读取磁盘上实际用于触发 Mihomo 的 `runtime-config.yaml`；
    /// 若顶层 `secret` 非空则脱敏为 `[REDACTED]` 并保持合法 YAML。
    pub(crate) fn read_runtime_yaml_redacted(
        &self,
    ) -> Result<(String, Option<i64>, bool), AppError> {
        let path = self.runtime_config_path();
        let bytes = match read_bounded(&path, 16 * 1024 * 1024) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(AppError::new(
                    ErrorCode::NotFound,
                    "runtime-config.yaml has not been generated yet",
                ));
            }
            Err(error) => return Err(storage_error(error)),
        };
        let modified_at = fs::metadata(&path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|ts| ts.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|dur| i64::try_from(dur.as_secs()).ok());
        let raw = String::from_utf8(bytes).map_err(storage_error)?;
        let (yaml, redacted) = redact_runtime_secret(&raw)?;
        Ok((yaml, modified_at, redacted))
    }

    /// Only compiler artifacts are copied back; source, scripts, settings and runtime stay untouched.
    pub fn copy_compilation_cache_from(&self, source: &Self) -> Result<(), AppError> {
        let mut total = 0;
        let src_paths = source.paths();
        let dst_paths = self.paths();
        for profile in self.list() {
            let src_dir = src_paths.compiled_profile_dir(profile.id.as_str());
            let dst_dir = dst_paths.compiled_profile_dir(profile.id.as_str());
            let entries = match fs::read_dir(&src_dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(storage_error(e)),
            };
            for entry in entries {
                let entry = entry.map_err(storage_error)?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let Some(hash) = name
                    .strip_suffix(".json")
                    .or_else(|| name.strip_suffix(".preview"))
                else {
                    continue;
                };
                if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                    continue;
                }
                let bytes =
                    read_bounded(&entry.path(), 64 * 1024 * 1024 - total).map_err(storage_error)?;
                total += bytes.len();
                if total > 64 * 1024 * 1024 {
                    return Err(storage_error("AI compilation cache exceeds 64 MiB"));
                }
                let target = dst_dir.join(name.as_ref());
                DataPaths::ensure_private_dir(&dst_dir).map_err(storage_error)?;
                atomic_write_private(&target, &bytes).map_err(storage_error)?;
            }
        }
        Ok(())
    }
}

fn redact_runtime_secret(raw: &str) -> Result<(String, bool), AppError> {
    let mut value: serde_yaml::Value = serde_yaml::from_str(raw).map_err(storage_error)?;
    let Some(mapping) = value.as_mapping_mut() else {
        return Ok((raw.to_owned(), false));
    };
    let secret_key = serde_yaml::Value::String("secret".into());
    let needs_redaction = mapping
        .get(&secret_key)
        .and_then(|v| match v {
            serde_yaml::Value::Null => None,
            serde_yaml::Value::String(s) if s.is_empty() => None,
            _ => Some(()),
        })
        .is_some();
    if !needs_redaction {
        return Ok((raw.to_owned(), false));
    }
    mapping.insert(secret_key, serde_yaml::Value::String("[REDACTED]".into()));
    let yaml = serde_yaml::to_string(&value).map_err(storage_error)?;
    Ok((yaml, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::{TestDir, profile};
    #[test]
    fn preview_preserves_sources_and_compiler_results_and_detects_edits() {
        let dir = TestDir::new("ai-preview");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mixed-port: 7897\nrules: ['MATCH,DIRECT']",
            )
            .unwrap();
        store.select(&id).unwrap();
        store
            .set_script(
                Some(&id),
                &crate::script::ProfileScript {
                    draft: "function main(c){c['test-random']=Math.random();return c}".into(),
                    active: Some(
                        "function main(c){c['test-random']=Math.random();return c}".into(),
                    ),
                    ..Default::default()
                },
            )
            .unwrap();
        let baseline = store.merged_yaml(&id).unwrap();
        let runtime = store
            .materialize_runtime(&id, "127.0.0.1:10000".parse().unwrap(), "test")
            .unwrap();
        let bytes = fs::read(&runtime).unwrap();
        let preview_path = dir.0.join("isolated");
        let mut preview = store.isolated_preview(preview_path.clone()).unwrap();
        assert_eq!(preview.store.merged_yaml(&id).unwrap(), baseline);
        preview.store.set_merge_yaml("log-level: debug\n").unwrap();
        assert!(preview.store.merged_yaml(&id).unwrap().contains("debug"));
        assert_eq!(store.preview_digest().unwrap(), preview.baseline);
        assert_eq!(fs::read(runtime).unwrap(), bytes);
        assert_eq!(store.merge(), &PipelineConfig::default());
        store.set_merge_yaml("log-level: info\n").unwrap();
        assert_ne!(store.preview_digest().unwrap(), preview.baseline);
        drop(preview);
        assert!(!preview_path.exists());
    }

    #[test]
    fn read_runtime_yaml_redacts_non_empty_secret_and_keeps_valid_yaml() {
        let dir = TestDir::new("runtime-redact");
        let mut store = FileProfileStore::open(&dir.0).unwrap();
        let id = ProfileId::parse("daily").unwrap();
        store
            .import(
                profile("daily", UpdatePolicy::Manual),
                "mixed-port: 7897\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        assert_eq!(
            store.read_runtime_yaml_redacted().unwrap_err().code,
            ErrorCode::NotFound
        );

        store
            .materialize_runtime(&id, "127.0.0.1:9090".parse().unwrap(), "super-secret-token")
            .unwrap();
        let (yaml, modified_at, redacted) = store.read_runtime_yaml_redacted().unwrap();
        assert!(redacted);
        assert!(modified_at.is_some());
        assert!(!yaml.contains("super-secret-token"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed["secret"].as_str(), Some("[REDACTED]"));
        assert_eq!(parsed["mixed-port"].as_u64(), Some(7897));

        // When internal socket is set and external controller is disabled, secret is empty -> not redacted.
        store.set_internal_socket(dir.0.join("mihomo.sock"));
        store
            .materialize_runtime(&id, "127.0.0.1:9090".parse().unwrap(), "unused-loopback")
            .unwrap();
        let (yaml_empty, _, redacted_empty) = store.read_runtime_yaml_redacted().unwrap();
        assert!(!redacted_empty);
        let parsed_empty: serde_yaml::Value = serde_yaml::from_str(&yaml_empty).unwrap();
        assert_eq!(parsed_empty["secret"].as_str(), Some(""));
    }
}
