//! Metadata checks run off the daemon loop. Only an explicit install stages files.
use super::*;
use crate::application::{ArtifactFetcher, app_update::SemanticVersion};
use crate::domain::{AppUpdateStatus, UpdateTarget};
use std::path::Path;

const BUILD: &str = env!("CARGO_PKG_VERSION");

fn asset_name() -> Result<String, AppError> {
    #[cfg(target_os = "macos")]
    {
        sidecar_target()?;
        Ok(crate::application::app_update::APP_ASSET_NAME.into())
    }
    #[cfg(not(target_os = "macos"))]
    crate::application::portable_update::asset_name()
}

pub(super) fn verify_install_location() -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    if current_app_bundle().is_none() {
        return Err(AppError::new(ErrorCode::PlatformFailed, "Update requires a packaged Verge.app"));
    }
    asset_name().map(|_| ())
}

pub(super) fn check_app(channel: signed_update::Channel, proxy: Option<String>) -> Result<AppUpdateStatus, AppError> {
    let next = signed_update::check(&mut app_fetcher(proxy, false)?,channel,BUILD,&asset_name()?)?;
    Ok(match next {
        Some(update) => AppUpdateStatus {
            current_version: Some(BUILD.to_owned()),
            latest_version: update.version,
            update_available: true,
            asset_url: update.url,
            release_notes: update.notes,
        },
        None => AppUpdateStatus {
            current_version: Some(BUILD.to_owned()),
            latest_version: BUILD.to_owned(),
            update_available: false,
            asset_url: String::new(),
            release_notes: None,
        },
    })
}

pub(super) struct Pending {
    pub channel: signed_update::Channel,
    directory: tempfile::TempDir,
    #[cfg(target_os = "macos")]
    staged: crate::application::app_update::StagedAppUpdate,
    #[cfg(not(target_os = "macos"))]
    update: signed_update::VerifiedUpdate,
}

pub(super) fn stage(channel:signed_update::Channel, proxy: Option<String>, version:&str, staging:&Path) -> Result<Pending,AppError> {
    let update = signed_update::check(&mut app_fetcher(proxy.clone(), false)?,channel,BUILD,&asset_name()?)?
        .filter(|u|u.version==version)
        .ok_or_else(||AppError::new(ErrorCode::Conflict, "Release changed. Check for updates again."))?;
    let directory = DataPaths::ensure_private_dir(staging)
        .and_then(|_|tempfile::Builder::new().prefix("release-").tempdir_in(staging))
        .map_err(|e|AppError::new(ErrorCode::StorageFailed,e.to_string()))?;
    let path = directory.path().join(&update.asset_name);
    signed_update::download(&mut app_fetcher(proxy,true)?, &update, &path)?;
    #[cfg(target_os = "macos")]
    let staged = {
        use crate::application::app_update::{DittoArchiver,MacCodesign,unpack_verified};
        let bundle=current_app_bundle().ok_or_else(||AppError::new(ErrorCode::PlatformFailed, "Missing Verge.app"))?;
        unpack_verified(&mut DittoArchiver::new(ProcessRunner),&mut MacCodesign,&bundle,directory.path(),&path,&update.version)?
    };
    Ok(Pending {
        channel, directory,
        #[cfg(target_os = "macos")]
        staged,
        #[cfg(not(target_os = "macos"))]
        update,
    })
}

pub(super) struct Installed {
    #[cfg(target_os = "macos")]
    trial: crate::application::mac_trial::Trial,
    #[cfg(not(target_os = "macos"))]
    package: Option<String>,
}

impl Pending {
    pub(super) fn apply(self) -> Result<Installed,AppError> {
        #[cfg(target_os = "macos")]
        {
            Ok(Installed { trial: crate::application::mac_trial::Trial::install(self.directory, &self.staged)? })
        }
        #[cfg(not(target_os = "macos"))]
        {
            use crate::application::portable_update;
            portable_update::prepare(&self.directory.path().join(self.update.asset_name), &self.update.sha256, &self.update.version)?;
            Ok(Installed { package:portable_update::is_system_package().then_some(self.update.version) })
        }
    }
}

impl Installed {
    pub(super) fn relaunch(self) -> Result<(),AppError> {
        #[cfg(target_os = "macos")]
        return self.trial.launch();
        #[cfg(not(target_os = "macos"))]
        {
            // Other formats have their own out-of-process worker waiting for exit.
            if let Some(version) = self.package {
                return crate::application::portable_update::relaunch_system_package(&version);
            }
            Ok(())
        }
    }
}

const PIN_URL: &str =
    "https://raw.githubusercontent.com/zzzgydi/verge/refs/heads/main/assets/mihomo/manifest.json";

fn pin_fetcher(proxy: Option<String>) -> Result<ReqwestArtifactFetcher, AppError> {
    ReqwestArtifactFetcher::with_local_proxy(
        Duration::from_secs(10),
        1024 * 1024,
        ["raw.githubusercontent.com".into(), "api.github.com".into()],
        proxy,
    )
}

pub(super) fn active_manifest(bundled: PathBuf, data: &Path, target: &str) -> PathBuf {
    let managed = crate::config::DataPaths::new(data)
        .bin_dir()
        .join("mihomo-manifest.json");
    let newer = || -> Result<bool, AppError> {
        let installed = SidecarManifest::load(&managed)?;
        let bundled = SidecarManifest::load(&bundled)?;
        Ok(
            SemanticVersion::parse(&installed.version)? > SemanticVersion::parse(&bundled.version)?
                && installed
                    .target(target)?
                    .verify_executable(&managed_sidecar_path(data))
                    .is_ok(),
        )
    };
    if newer().unwrap_or(false) {
        managed
    } else {
        bundled
    }
}

pub(super) enum Check {
    App(signed_update::Channel, Option<String>),
    Tap(Option<String>),
    Mihomo(PathBuf, Option<String>),
}

impl Backend {
    pub(super) fn version_check(&mut self, target: UpdateTarget) -> Check {
        match target {
            UpdateTarget::App => Check::App(self.settings.get().update_channel, self.local_proxy_url()),
            UpdateTarget::Mihomo => {
                Check::Mihomo(self.config.manifest.clone(), self.local_proxy_url())
            }
            UpdateTarget::Tap => Check::Tap(self.tap_status().version),
        }
    }
}

impl Check {
    pub(super) fn run(self) -> Result<Option<AppUpdateStatus>, AppError> {
        match self {
            Self::App(channel, proxy) => check_app(channel,proxy).map(Some),
            Self::Tap(version) => crate::tap::sidecar::check_tap_core_update(version.as_deref()),
            Self::Mihomo(path, proxy) => {
                let current = SidecarManifest::load(&path)?;
                check_mihomo(&mut pin_fetcher(proxy)?, current.version).map(Some)
            }
        }
    }
}

fn check_mihomo(
    fetcher: &mut impl ArtifactFetcher,
    current: String,
) -> Result<AppUpdateStatus, AppError> {
    let pin = SidecarManifest::parse(&fetcher.fetch(PIN_URL)?)?;
    let asset_url = pin.target(sidecar_target()?)?.download_url.clone();
    let latest = SemanticVersion::parse(&pin.version)?;
    let available = latest > SemanticVersion::parse(&current)?;
    // A release may have no notes. The validated Verge pin remains authoritative.
    let release_notes = if available {
        let url = format!("https://api.github.com/repos/MetaCubeX/mihomo/releases/tags/v{latest}");
        fetcher
            .fetch(&url)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|json| {
                json["body"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
    } else {
        None
    };
    Ok(AppUpdateStatus {
        current_version: Some(current),
        latest_version: pin.version,
        update_available: available,
        asset_url,
        release_notes,
    })
}

pub(super) struct Candidate {
    pub binary: PathBuf,
    pub manifest: PathBuf,
    pub digest: String,
}

fn confirmed_pin(bytes: &[u8], current: &str, expected: &str) -> Result<SidecarManifest, AppError> {
    let pin = SidecarManifest::parse(bytes)?;
    if pin.version != expected
        || SemanticVersion::parse(expected)? <= SemanticVersion::parse(current)?
    {
        return Err(AppError::new(
            ErrorCode::Conflict,
            "Mihomo release changed. Check for updates again.",
        ));
    }
    Ok(pin)
}

pub(super) fn stage_mihomo(
    config: &BackendConfig,
    version: &str,
    proxy: Option<String>,
) -> Result<Candidate, AppError> {
    let current = SidecarManifest::load(&config.manifest)?;
    let bytes = pin_fetcher(proxy.clone())?.fetch(PIN_URL)?;
    let pin = confirmed_pin(&bytes, &current.version, version)?;
    let target = pin.target(sidecar_target()?)?;
    let staging = config.paths().updates_dir().join("mihomo");
    let binary = download_mihomo_candidate(&mut mihomo_download_fetcher(proxy)?, target, &staging)?;
    let manifest = staging.join("manifest.json");
    crate::config::restore_runtime_artifact(&manifest, &bytes)?;
    Ok(Candidate {
        binary,
        manifest,
        digest: target.executable_sha256.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Metadata(Vec<String>);
    impl ArtifactFetcher for Metadata {
        fn fetch(&mut self, url: &str) -> Result<Vec<u8>, AppError> {
            self.0.push(url.into());
            if url == PIN_URL {
                let mut pin: serde_json::Value =
                    serde_json::from_str(include_str!("../../../../assets/mihomo/manifest.json"))
                        .unwrap();
                pin["version"] = "1.20.0".into();
                return Ok(pin.to_string().into_bytes());
            }
            assert!(url.ends_with("/tags/v1.20.0"));
            Ok(br#"{"body":"Release notes"}"#.to_vec())
        }
    }
    #[test]
    fn check_reads_only_metadata_and_never_offers_a_downgrade() {
        let mut fetcher = Metadata(vec![]);
        let check = check_mihomo(&mut fetcher, "1.19.9".into()).unwrap();
        assert!(check.update_available);
        assert_eq!(check.release_notes.as_deref(), Some("Release notes"));
        assert_eq!(fetcher.0.len(), 2);
        for v in ["1.20.0", "1.21.0"] {
            assert!(
                !check_mihomo(&mut fetcher, v.into())
                    .unwrap()
                    .update_available
            );
        }
        assert_eq!(fetcher.0.len(), 4);
    }

    #[test]
    fn mihomo_install_requires_the_newer_reviewed_pin() {
        let bytes = Metadata(Vec::new()).fetch(PIN_URL).unwrap();
        assert!(confirmed_pin(&bytes, "1.19.0", "1.20.0").is_ok());
        for (current, expected) in [
            ("1.19.0", "1.19.9"),
            ("1.21.0", "1.20.0"),
            ("1.20.0", "1.20.0"),
        ] {
            assert_eq!(
                confirmed_pin(&bytes, current, expected).unwrap_err().code,
                ErrorCode::Conflict
            );
        }
    }

    #[test]
    fn managed_mihomo_survives_restart_only_with_the_matching_binary() {
        use sha2::{Digest, Sha256};
        let (mut backend, data) = super::super::tests::test_backend("managed-mihomo");
        let target = sidecar_target().unwrap();
        let bundled = backend.config.manifest.clone();
        let mut pin: serde_json::Value =
            serde_json::from_slice(&Metadata(Vec::new()).fetch(PIN_URL).unwrap()).unwrap();
        pin["version"] = "1.19.0".into();
        fs::write(&bundled, pin.to_string()).unwrap();
        let binary = data.join("candidate");
        let manifest = data.join("candidate.json");
        let digest = hex::encode(Sha256::digest(b"managed"));
        fs::write(&binary, b"managed").unwrap();
        pin["version"] = "1.20.0".into();
        pin["targets"][target]["executable_sha256"] = digest.clone().into();
        fs::write(&manifest, pin.to_string()).unwrap();
        backend
            .apply_mihomo_candidate(
                Candidate {
                    binary,
                    manifest,
                    digest,
                },
                "1.20.0".into(),
            )
            .unwrap();
        assert_ne!(backend.config.manifest, bundled);
        assert_eq!(
            backend.initial_snapshot().mihomo_version.as_deref(),
            Some("1.20.0")
        );
        assert_eq!(
            active_manifest(bundled.clone(), &data, target),
            backend.config.manifest
        );
        assert_eq!(fs::read(&backend.config.binary).unwrap(), b"managed");
        fs::write(&backend.config.binary, b"modified").unwrap();
        assert_eq!(active_manifest(bundled.clone(), &data, target), bundled);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn failed_manifest_activation_restores_the_previous_binary() {
        use sha2::{Digest, Sha256};
        let (mut backend, data) = super::super::tests::test_backend("rollback-mihomo");
        let old_manifest = backend.config.manifest.clone();
        backend.config.binary = managed_sidecar_path(&data);
        fs::create_dir_all(backend.config.binary.parent().unwrap()).unwrap();
        fs::write(&backend.config.binary, b"original").unwrap();
        let binary = data.join("candidate");
        fs::write(&binary, b"new").unwrap();
        let candidate = Candidate {
            binary,
            manifest: data.join("missing.json"),
            digest: hex::encode(Sha256::digest(b"new")),
        };
        assert!(
            backend
                .apply_mihomo_candidate(candidate, "1.20.0".into())
                .is_err()
        );
        assert_eq!(backend.config.manifest, old_manifest);
        assert_eq!(fs::read(&backend.config.binary).unwrap(), b"original");
        fs::remove_dir_all(data).unwrap();
    }
}
