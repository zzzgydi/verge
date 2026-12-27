use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::domain::{AppError, ErrorCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[cfg(windows)]
pub const SIDECAR_BINARY_NAME: &str = "verge-mihomo.exe";
#[cfg(not(windows))]
pub const SIDECAR_BINARY_NAME: &str = "verge-mihomo";
#[cfg(windows)]
pub const LEGACY_SIDECAR_BINARY_NAME: &str = "mihomo.exe";
#[cfg(not(windows))]
pub const LEGACY_SIDECAR_BINARY_NAME: &str = "mihomo";

pub fn managed_sidecar_path(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join(SIDECAR_BINARY_NAME)
}

pub fn legacy_managed_sidecar_path(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join(LEGACY_SIDECAR_BINARY_NAME)
}

pub fn bundled_sidecar_path(resources: &Path) -> PathBuf {
    resources.join("bin").join(SIDECAR_BINARY_NAME)
}

pub fn resolve_bundled_manifest(resources: &Path) -> Option<PathBuf> {
    [
        resources.join("mihomo-manifest.json"),
        resources.join("sidecar").join("manifest.json"),
        resources.join("manifest.json"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

pub fn cleanup_legacy_managed_sidecar(data_dir: &Path) {
    let legacy = legacy_managed_sidecar_path(data_dir);
    if legacy.is_file() {
        let _ = fs::remove_file(legacy);
    }
}

/// Resolve the Mihomo sidecar executable path and smoothly migrate any verified
/// legacy `bin/mihomo` in `data_dir` to `bin/verge-mihomo`.
pub fn resolve_sidecar_binary(
    env_override: Option<PathBuf>,
    data_dir: &Path,
    bundled_resources: Option<&Path>,
    manifest_path: &Path,
    target: &str,
) -> PathBuf {
    if let Some(override_path) = env_override {
        return override_path;
    }

    let managed = managed_sidecar_path(data_dir);
    let legacy = legacy_managed_sidecar_path(data_dir);
    let manifest_target = SidecarManifest::load(manifest_path)
        .ok()
        .and_then(|manifest| manifest.target(target).ok().cloned());

    if let Some(expected) = manifest_target.as_ref() {
        if expected.verify_executable(&managed).is_ok() {
            cleanup_legacy_managed_sidecar(data_dir);
            return managed;
        }
        if expected.verify_executable(&legacy).is_ok() {
            if fs::rename(&legacy, &managed).is_ok() {
                return managed;
            }
            return legacy;
        }
    }

    if let Some(resources) = bundled_resources {
        for candidate in [
            bundled_sidecar_path(resources),
            resources.join("sidecar").join(SIDECAR_BINARY_NAME),
            resources.join(SIDECAR_BINARY_NAME),
            resources.join("bin").join(LEGACY_SIDECAR_BINARY_NAME),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }

    managed
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct SidecarManifest {
    pub schema_version: u32,
    pub version: String,
    pub release_url: String,
    pub targets: std::collections::BTreeMap<String, SidecarTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactInstall {
    pub active: PathBuf,
    pub previous: Option<PathBuf>,
}

pub fn install_verified_artifact(
    candidate: impl AsRef<Path>,
    active: impl AsRef<Path>,
    expected_sha256: &str,
) -> Result<ArtifactInstall, AppError> {
    validate_sha256(expected_sha256)?;
    let candidate = candidate.as_ref();
    let active = active.as_ref();
    let bytes = fs::read(candidate).map_err(sidecar_error)?;
    let actual = hex::encode(Sha256::digest(&bytes));
    if actual != expected_sha256.to_ascii_lowercase() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("artifact digest mismatch: expected {expected_sha256}, got {actual}"),
        ));
    }
    if let Some(parent) = active.parent() {
        fs::create_dir_all(parent).map_err(sidecar_error)?;
    }
    let staged = active.with_extension("staged");
    let previous = active.with_extension("previous");
    fs::write(&staged, bytes).map_err(sidecar_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(candidate)
            .map_err(sidecar_error)?
            .permissions()
            .mode();
        fs::set_permissions(&staged, fs::Permissions::from_mode(mode)).map_err(sidecar_error)?;
    }
    if previous.exists() {
        fs::remove_file(&previous).map_err(sidecar_error)?;
    }
    let had_active = active.exists();
    if had_active {
        fs::rename(active, &previous).map_err(sidecar_error)?;
    }
    if let Err(error) = fs::rename(&staged, active) {
        if had_active {
            let _ = fs::rename(&previous, active);
        }
        return Err(sidecar_error(error));
    }
    Ok(ArtifactInstall {
        active: active.to_owned(),
        previous: had_active.then_some(previous),
    })
}

impl ArtifactInstall {
    pub fn commit(self) -> Result<(), AppError> {
        if let Some(previous) = self.previous {
            match fs::remove_file(previous) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(sidecar_error(error)),
            }
        }
        Ok(())
    }

    pub fn rollback(self) -> Result<(), AppError> {
        if let Some(previous) = self.previous {
            fs::remove_file(&self.active).map_err(sidecar_error)?;
            fs::rename(previous, self.active).map_err(sidecar_error)
        } else {
            fs::remove_file(self.active).map_err(sidecar_error)
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct SidecarTarget {
    pub asset: String,
    pub download_url: String,
    pub archive_sha256: String,
    pub executable_sha256: String,
}

impl SidecarManifest {
    pub fn load(path: &Path) -> Result<Self, AppError> {
        let bytes = fs::read(path).map_err(sidecar_error)?;
        Self::parse(&bytes)
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, AppError> {
        let manifest: Self = serde_json::from_slice(bytes).map_err(sidecar_error)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn target(&self, target: &str) -> Result<&SidecarTarget, AppError> {
        self.targets.get(target).ok_or_else(|| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("Mihomo manifest has no asset for target {target}"),
            )
        })
    }

    fn validate(&self) -> Result<(), AppError> {
        if self.schema_version != 1 {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format!(
                    "unsupported Mihomo manifest schema version: {}",
                    self.schema_version
                ),
            ));
        }
        if self.version.trim().is_empty() || self.targets.is_empty() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "Mihomo manifest has no version or targets",
            ));
        }
        for target in self.targets.values() {
            validate_sha256(&target.archive_sha256)?;
            validate_sha256(&target.executable_sha256)?;
            if !target
                .download_url
                .starts_with("https://github.com/MetaCubeX/mihomo/releases/")
            {
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    "Mihomo asset URL is not an official GitHub release URL",
                ));
            }
        }
        Ok(())
    }
}

impl SidecarTarget {
    pub fn verify_archive(&self, path: &Path) -> Result<(), AppError> {
        verify_sha256(path, &self.archive_sha256)
    }

    pub fn verify_executable(&self, path: &Path) -> Result<(), AppError> {
        verify_sha256(path, &self.executable_sha256)
    }
}

fn verify_sha256(path: &Path, expected: &str) -> Result<(), AppError> {
    let bytes = fs::read(path).map_err(|error| {
        AppError::new(
            ErrorCode::CoreUnavailable,
            format!("cannot read Mihomo file {}: {error}", path.display()),
        )
    })?;
    let actual = hex::encode(Sha256::digest(bytes));
    if actual == expected {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorCode::CoreUnavailable,
            format!(
                "Mihomo SHA-256 mismatch for {}: expected {expected}, got {actual}",
                path.display()
            ),
        ))
    }
}

fn validate_sha256(value: &str) -> Result<(), AppError> {
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "Mihomo manifest contains an invalid SHA-256",
        ))
    }
}

fn sidecar_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::CoreUnavailable, error.to_string())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn verifies_file_digest_and_rejects_tampering() {
        let path = std::env::temp_dir().join(format!(
            "verge-sidecar-hash-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&path, b"mihomo").unwrap();
        let digest = hex::encode(Sha256::digest(b"mihomo"));
        verify_sha256(&path, &digest).unwrap();
        let error = verify_sha256(&path, &"0".repeat(64)).unwrap_err();
        assert!(error.message.contains("mismatch"));
        let _ = fs::remove_file(path);
    }

    fn test_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "verge-artifact-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn installs_verified_artifact_and_commits_previous_version() {
        let dir = test_dir("commit");
        let candidate = dir.join("candidate");
        let active = dir.join("active");
        fs::write(&candidate, b"new artifact").unwrap();
        fs::write(&active, b"old artifact").unwrap();
        let digest = hex::encode(Sha256::digest(b"new artifact"));

        let install = install_verified_artifact(&candidate, &active, &digest).unwrap();
        let previous = install.previous.clone().unwrap();
        assert_eq!(fs::read(&active).unwrap(), b"new artifact");
        assert_eq!(fs::read(&previous).unwrap(), b"old artifact");
        assert_eq!(fs::read(&candidate).unwrap(), b"new artifact");

        install.commit().unwrap();
        assert!(!previous.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rolls_back_to_previous_artifact() {
        let dir = test_dir("rollback");
        let candidate = dir.join("candidate");
        let active = dir.join("active");
        fs::write(&candidate, b"new artifact").unwrap();
        fs::write(&active, b"old artifact").unwrap();
        let digest = hex::encode(Sha256::digest(b"new artifact"));

        install_verified_artifact(&candidate, &active, &digest)
            .unwrap()
            .rollback()
            .unwrap();

        assert_eq!(fs::read(&active).unwrap(), b"old artifact");
        assert!(!active.with_extension("previous").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bad_digest_leaves_active_artifact_untouched() {
        let dir = test_dir("bad-digest");
        let candidate = dir.join("candidate");
        let active = dir.join("active");
        fs::write(&candidate, b"new artifact").unwrap();
        fs::write(&active, b"old artifact").unwrap();

        let error = install_verified_artifact(&candidate, &active, &"0".repeat(64)).unwrap_err();

        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(fs::read(&active).unwrap(), b"old artifact");
        assert!(!active.with_extension("staged").exists());
        assert!(!active.with_extension("previous").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rollback_removes_a_first_install() {
        let dir = test_dir("first-install");
        let candidate = dir.join("candidate");
        let active = dir.join("active");
        fs::write(&candidate, b"new artifact").unwrap();
        let digest = hex::encode(Sha256::digest(b"new artifact"));

        install_verified_artifact(&candidate, &active, &digest)
            .unwrap()
            .rollback()
            .unwrap();

        assert!(!active.exists());
        let _ = fs::remove_dir_all(dir);
    }

    fn write_test_manifest(dir: &Path, target: &str, executable: &[u8]) -> PathBuf {
        let digest = hex::encode(Sha256::digest(executable));
        let manifest_path = dir.join("manifest.json");
        let json = serde_json::json!({
            "schema_version": 1,
            "version": "1.19.35",
            "release_url": "https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.35",
            "targets": {
                target: {
                    "asset": "mihomo-darwin-arm64-v1.19.35.gz",
                    "download_url": "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.35/mihomo-darwin-arm64-v1.19.35.gz",
                    "archive_sha256": digest,
                    "executable_sha256": digest,
                }
            }
        });
        fs::write(&manifest_path, serde_json::to_vec(&json).unwrap()).unwrap();
        manifest_path
    }

    #[test]
    fn resolve_sidecar_migrates_verified_legacy_managed_binary() {
        let dir = test_dir("migrate-legacy");
        let data_dir = dir.join("data");
        let resources = dir.join("Resources");
        fs::create_dir_all(data_dir.join("bin")).unwrap();
        fs::create_dir_all(resources.join("bin")).unwrap();

        let payload = b"verified-mihomo-binary";
        let manifest = write_test_manifest(&dir, "aarch64-apple-darwin", payload);
        let legacy = legacy_managed_sidecar_path(&data_dir);
        let managed = managed_sidecar_path(&data_dir);
        let bundled = bundled_sidecar_path(&resources);
        fs::write(&legacy, payload).unwrap();
        fs::write(&bundled, payload).unwrap();

        let resolved = resolve_sidecar_binary(
            None,
            &data_dir,
            Some(&resources),
            &manifest,
            "aarch64-apple-darwin",
        );

        assert_eq!(resolved, managed);
        assert!(managed.is_file());
        assert!(!legacy.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_sidecar_cleans_legacy_when_managed_is_valid_and_falls_back_to_bundled() {
        let dir = test_dir("cleanup-and-bundled");
        let data_dir = dir.join("data");
        let resources = dir.join("Resources");
        fs::create_dir_all(data_dir.join("bin")).unwrap();
        fs::create_dir_all(resources.join("bin")).unwrap();

        let payload = b"verified-mihomo-binary";
        let manifest = write_test_manifest(&dir, "aarch64-apple-darwin", payload);
        let legacy = legacy_managed_sidecar_path(&data_dir);
        let managed = managed_sidecar_path(&data_dir);
        let bundled = bundled_sidecar_path(&resources);
        fs::write(&bundled, payload).unwrap();
        fs::write(&legacy, b"stale-old-binary").unwrap();

        // Unverified legacy binary is ignored in favor of bundled verge-mihomo.
        let resolved = resolve_sidecar_binary(
            None,
            &data_dir,
            Some(&resources),
            &manifest,
            "aarch64-apple-darwin",
        );
        assert_eq!(resolved, bundled);

        // Once managed verge-mihomo is valid, lingering legacy file is cleaned up.
        fs::write(&managed, payload).unwrap();
        let resolved = resolve_sidecar_binary(
            None,
            &data_dir,
            Some(&resources),
            &manifest,
            "aarch64-apple-darwin",
        );
        assert_eq!(resolved, managed);
        assert!(!legacy.exists());

        // Explicit env override always wins.
        let custom = dir.join("custom-mihomo");
        let resolved = resolve_sidecar_binary(
            Some(custom.clone()),
            &data_dir,
            Some(&resources),
            &manifest,
            "aarch64-apple-darwin",
        );
        assert_eq!(resolved, custom);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_bundled_manifest_and_sidecar_support_portable_archive_layouts() {
        let dir = test_dir("portable-layout");
        let data_dir = dir.join("data");
        let portable = dir.join("Verge-portable");
        let sidecar_dir = portable.join("sidecar");
        fs::create_dir_all(&sidecar_dir).unwrap();

        let payload = b"portable-mihomo-binary";
        let sidecar_manifest = sidecar_dir.join("manifest.json");
        let sidecar_bin = sidecar_dir.join(SIDECAR_BINARY_NAME);
        let manifest_src = write_test_manifest(&dir, "x86_64-unknown-linux-gnu", payload);
        fs::copy(&manifest_src, &sidecar_manifest).unwrap();
        fs::write(&sidecar_bin, payload).unwrap();

        assert_eq!(
            resolve_bundled_manifest(&portable).as_deref(),
            Some(sidecar_manifest.as_path())
        );
        assert_eq!(
            resolve_sidecar_binary(
                None,
                &data_dir,
                Some(&portable),
                &sidecar_manifest,
                "x86_64-unknown-linux-gnu",
            ),
            sidecar_bin
        );

        // Flat executable-adjacent fallback works when sidecar/ is absent.
        fs::remove_dir_all(&sidecar_dir).unwrap();
        let flat_manifest = portable.join("manifest.json");
        let flat_bin = portable.join(SIDECAR_BINARY_NAME);
        fs::copy(&manifest_src, &flat_manifest).unwrap();
        fs::write(&flat_bin, payload).unwrap();
        assert_eq!(
            resolve_bundled_manifest(&portable).as_deref(),
            Some(flat_manifest.as_path())
        );
        assert_eq!(
            resolve_sidecar_binary(
                None,
                &data_dir,
                Some(&portable),
                &flat_manifest,
                "x86_64-unknown-linux-gnu",
            ),
            flat_bin
        );

        let _ = fs::remove_dir_all(dir);
    }
}
