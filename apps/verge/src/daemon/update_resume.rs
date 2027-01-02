//! Separate one-shot records for verified app updates and optional TUN restoration.
//! System proxy intent already has its own persistent setting and startup checks.
use super::*;
use crate::{
    application::RuntimeControl as _,
    domain::{ProxyGroup, RunMode},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io, path::Path};

const MAX_AGE_SECONDS: i64 = 5 * 60;
const MAX_BYTES: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Resume {
    version: String,
    recorded_at: i64,
    profile: ProfileId,
    mode: RunMode,
    selections: BTreeMap<String, String>,
    tun: bool,
}

// Group and node labels are arbitrary subscription data. Persist only digests,
// then resolve them against the new core's actual selectors and members.
fn digest(label: &str) -> String {
    hex::encode(Sha256::digest(label.as_bytes()))
}

fn selections(groups: &[ProxyGroup]) -> BTreeMap<String, String> {
    groups
        .iter()
        .filter(|group| group.kind.eq_ignore_ascii_case("selector"))
        .filter_map(|group| Some((digest(&group.name), digest(group.selected.as_ref()?))))
        .collect()
}

impl Resume {
    fn matches(&self, version: &str, profile: Option<&ProfileId>, now: i64) -> bool {
        self.version == version
            && profile == Some(&self.profile)
            && (0..=MAX_AGE_SECONDS).contains(&now.saturating_sub(self.recorded_at))
    }

    fn desired_member<'a>(&self, group: &'a ProxyGroup) -> Option<&'a str> {
        if !group.kind.eq_ignore_ascii_case("selector") {
            return None;
        }
        let saved = self.selections.get(&digest(&group.name))?;
        group
            .members
            .iter()
            .find(|node| digest(node) == *saved)
            .map(String::as_str)
    }
}

fn storage_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

fn clear(path: &Path) -> Result<(), AppError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.map_err(storage_error),
    }
}

fn take(path: &Path) -> Result<Option<Resume>, AppError> {
    let bytes = crate::config::read_bounded(path, MAX_BYTES);
    if matches!(&bytes, Err(error) if error.kind() == io::ErrorKind::NotFound) {
        return Ok(None);
    }
    // Even corrupt or stale records are consumed. Never apply if removal failed.
    clear(path)?;
    serde_json::from_slice(&bytes.map_err(storage_error)?)
        .map(Some)
        .map_err(|_| storage_error("Invalid update resume record"))
}

// The single daemon replaces or clears the slot for every confirmed install.
// Only a trial child inherits a launch marker; rollback and manual launches
// discard the slot without touching the core.
fn trial_launch() -> bool {
    #[cfg(target_os = "macos")]
    let key = "VERGE_MAC_UPDATE_TRIAL";
    #[cfg(target_os = "windows")]
    let key = "VERGE_UPDATE_TRIAL";
    #[cfg(target_os = "linux")]
    let key = if crate::application::portable_update::is_system_package() {
        "VERGE_PACKAGE_TRIAL"
    } else {
        "VERGE_UPDATE_TRIAL"
    };
    env::var_os(key).is_some_and(|value| !value.is_empty())
}

impl Backend {
    fn update_resume_path(&self) -> PathBuf {
        self.config.paths().updates_dir().join("resume.json")
    }

    pub(super) fn clear_update_resume(&mut self) {
        if let Err(error) = clear(&self.update_resume_path()) {
            self.log_app(
                "warning",
                format!("清理更新恢复记录失败: {}", error.message),
            );
        }
    }

    // Called only after staging, signature verification and the final channel check.
    pub(super) fn record_update_resume(&mut self, version: &str) -> Result<(), AppError> {
        let path = self.update_resume_path();
        clear(&path)?;
        if self.tun_recovery_active() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "TUN recovery in progress. Retry the update when it finishes.",
            ));
        }
        let (Some(profile), Some(engine)) = (self.profiles.selected(), self.engine.as_mut()) else {
            return Ok(());
        };
        let resume = Resume {
            version: version.to_owned(),
            recorded_at: unix_timestamp()?,
            profile: profile.clone(),
            mode: engine.runtime.mode()?,
            selections: selections(&engine.runtime.proxy_groups()?.groups),
            tun: self.tun_lease.is_some(),
        };
        let bytes = serde_json::to_vec(&resume).map_err(storage_error)?;
        if bytes.len() > MAX_BYTES {
            return Err(storage_error("Update resume record is too large"));
        }
        DataPaths::ensure_private_dir(&self.config.paths().updates_dir()).map_err(storage_error)?;
        crate::config::restore_runtime_artifact(&path, &bytes)
    }

    fn startup_tun_path(&self) -> PathBuf {
        self.config.paths().runtime_dir().join("tun-on-exit")
    }

    pub(super) fn record_tun_on_clean_exit(&mut self) {
        let path = self.startup_tun_path();
        let active = self.settings.get().restore_tun_on_startup
            && !self.config.channel.is_dev()
            && !self.tun_recovery_active()
            && self
                .tun_lease
                .as_ref()
                .is_some_and(crate::platform::TunLease::connected);
        let result = match self.profiles.selected().filter(|_| active) {
            Some(id) => crate::config::atomic_write_private(&path, id.as_str().as_bytes())
                .map_err(storage_error),
            None => clear(&path),
        };
        if let Err(error) = result {
            self.log_app(
                "warning",
                format!("保存 TUN 启动状态失败: {}", error.message),
            );
        }
    }

    // Consume before starting a core, including failed or deferred startup.
    pub(super) fn consume_tun_startup_record(&mut self) {
        let path = self.startup_tun_path();
        let saved = crate::config::read_bounded_config(&path, 64);
        if let Err(error) = clear(&path) {
            self.log_app(
                "warning",
                format!("清理 TUN 启动状态失败: {}", error.message),
            );
            return;
        }
        match saved {
            Ok(Some(bytes)) => {
                self.startup_tun_profile = self
                    .profiles
                    .selected()
                    .filter(|id| id.as_str().as_bytes() == bytes)
                    .cloned();
            }
            Ok(None) => {}
            Err(error) => self.log_app(
                "warning",
                format!("读取 TUN 启动状态失败: {}", error.into_app_error().message),
            ),
        }
    }

    // Only the ordinary and composed startup paths call this after core health checks.
    pub(super) fn resume_on_startup(&mut self) {
        let saved = self.startup_tun_profile.take();
        if saved.is_some()
            && saved.as_ref() == self.profiles.selected()
            && self.settings.get().restore_tun_on_startup
            && !self.config.channel.is_dev()
            && !trial_launch()
            && self.startup_config_quarantine.is_none()
            && self.tun_failure_alert.is_none()
            && self.tun_lease.is_none()
        {
            self.clear_update_resume();
            if let Err(error) = self
                .tun_toggle_settings(true)
                .and_then(|s| self.set_tun_network(&s))
            {
                let fallback_error = self.verify_update_fallback().err();
                self.helper_tun_failure(
                    &format!("TUN startup restore failed: {error}"),
                    fallback_error,
                );
                // A Windows login can start only the tray, with no GUI to show the alert.
                #[cfg(windows)]
                if let Some(alert) = &self.tun_failure_alert {
                    self.notify_tun_recovery_failed(alert);
                }
            }
            return;
        }
        if let Err(error) = self.try_resume_after_update() {
            self.log_app(
                "warning",
                format!(
                    "更新后恢复代理状态失败: {}",
                    self.redact_tun_text(&error.message)
                ),
            );
        }
    }

    fn try_resume_after_update(&mut self) -> Result<(), AppError> {
        let Some(resume) = take(&self.update_resume_path())? else {
            return Ok(());
        };
        if self.config.channel.is_dev()
            || !trial_launch()
            || !resume.matches(
                env!("CARGO_PKG_VERSION"),
                self.profiles.selected(),
                unix_timestamp()?,
            )
        {
            return Ok(());
        }
        if let Err(error) = self.apply_update_resume(&resume) {
            if !resume.tun {
                return Err(error);
            }
            // set_tun_network already checks helper compatibility and rolls back.
            // Verify the fallback before reporting it in the persistent TUN alert.
            let fallback_error = self.verify_update_fallback().err();
            self.helper_tun_failure(&format!("Update resume failed: {error}"), fallback_error);
        }
        Ok(())
    }

    fn verify_update_fallback(&mut self) -> Result<(), AppError> {
        let Some(engine) = self.engine.as_mut() else {
            return Err(self.runtime_unavailable());
        };
        if engine.runtime.network_settings()?.tun_enabled {
            return Err(AppError::new(ErrorCode::Conflict, "TUN is still enabled"));
        }
        Ok(())
    }

    fn apply_update_resume(&mut self, resume: &Resume) -> Result<(), AppError> {
        let Some(engine) = self.engine.as_mut() else {
            return Err(self.runtime_unavailable());
        };
        engine.runtime.set_mode(resume.mode)?;
        for group in engine.runtime.proxy_groups()?.groups {
            if let Some(node) = resume.desired_member(&group)
                && group.selected.as_deref() != Some(node)
            {
                engine.runtime.select_proxy(&group.name, node)?;
            }
        }
        if resume.tun {
            let mut settings = engine.runtime.network_settings()?;
            settings.tun_enabled = true;
            self.set_tun_network(&settings)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Resume {
        Resume {
            version: "1.2.3-beta.4".into(),
            recorded_at: 100,
            profile: ProfileId::parse("selected").unwrap(),
            mode: RunMode::Global,
            selections: BTreeMap::new(),
            tun: false,
        }
    }

    #[test]
    fn exact_build_profile_and_short_window_are_required() {
        let saved = sample();
        let profile = Some(&saved.profile);
        assert!(saved.matches(&saved.version, profile, 100 + MAX_AGE_SECONDS));
        assert!(!saved.matches("1.2.3", profile, 100));
        assert!(!saved.matches(&saved.version, None, 100));
        assert!(!saved.matches(
            &saved.version,
            Some(&ProfileId::parse("other").unwrap()),
            100
        ));
        assert!(!saved.matches(&saved.version, profile, 99));
        assert!(!saved.matches(&saved.version, profile, 101 + MAX_AGE_SECONDS));
    }

    #[test]
    fn only_current_selector_members_can_be_restored_without_storing_labels() {
        let mut group = ProxyGroup {
            name: "private-group".into(),
            kind: "Selector".into(),
            selected: Some("private-node".into()),
            members: vec!["private-node".into(), "other".into()],
        };
        let mut saved = sample();
        saved.selections = selections(std::slice::from_ref(&group));
        let json = serde_json::to_string(&saved).unwrap();
        assert!(!json.contains("private-"));
        group.selected = Some("other".into());
        assert_eq!(saved.desired_member(&group), Some("private-node"));
        group.kind = "URLTest".into();
        assert!(saved.desired_member(&group).is_none());
        assert!(selections(std::slice::from_ref(&group)).is_empty());
        group.kind = "Selector".into();
        group.members.remove(0);
        assert!(saved.desired_member(&group).is_none());
    }

    #[test]
    fn consume_once_even_if_the_record_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resume.json");
        fs::write(&path, serde_json::to_vec(&sample()).unwrap()).unwrap();
        let resume = take(&path).unwrap().unwrap();
        assert_eq!(resume.mode, RunMode::Global);
        assert!(!resume.tun);
        assert!(take(&path).unwrap().is_none());
        fs::write(&path, b"{").unwrap();
        assert!(take(&path).is_err());
        assert!(!path.exists());
    }
}
