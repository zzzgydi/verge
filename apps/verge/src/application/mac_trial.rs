//! The old daemon supervises one trial after releasing its IPC and network
//! ownership. Only the new GUI can acknowledge its first successful handshake.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

use super::app_update::{
    APP_BUNDLE_NAME, APP_EXECUTABLE_NAME, CodeSignVerifier, DittoArchiver, MacCodesign,
    StagedAppUpdate, install_staged_application_update, swap_bundle,
};
use crate::{
    config::DataPaths,
    domain::{AppError, ErrorCode},
    platform::{ProcessRunner, SingleInstance, TrayCommand, current_app_bundle, current_uid},
};

const TRIAL: &str = "VERGE_MAC_UPDATE_TRIAL";
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);

fn failed(e: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::PlatformFailed, format!("Verge update: {e}"))
}

fn trial_path() -> Option<PathBuf> {
    let id = env::var(TRIAL).ok()?;
    if !id.starts_with("release-") || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let root = DataPaths::new(crate::daemon::data_directory().ok()?).updates_dir();
    Some(root.join("app").join(id))
}

pub(crate) fn confirm_startup() {
    if let Some(dir) = trial_path()
        && dir.is_dir() && !dir.join("stop").exists()
        && let Err(error) = fs::write(dir.join("ready"), env!("CARGO_PKG_VERSION"))
    {
        eprintln!("Failed to acknowledge Verge startup: {error}");
    }
}

pub(crate) fn watch_shutdown(quit: Sender<TrayCommand>) {
    let Some(dir) = trial_path() else { return };
    thread::spawn(move || {
        let until = Instant::now() + WAIT + Duration::from_secs(15);
        while Instant::now() < until && dir.exists() {
            if dir.join("stop").exists() {
                let _ = quit.send(TrayCommand::Quit);
                return;
            }
            thread::sleep(POLL);
        }
    });
}

pub(crate) struct Trial {
    target: PathBuf,
    directory: PathBuf,
    version: String,
    identity: String,
}

fn healthy(child: &mut Child, ready: &Path, version: &str, timeout: Duration) -> io::Result<bool> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            return Ok(false);
        }
        if fs::read_to_string(ready).is_ok_and(|value| value == version) {
            return Ok(true);
        }
        thread::sleep(POLL);
    }
    Ok(false)
}

impl Trial {
    pub(crate) fn install(dir: tempfile::TempDir, staged: &StagedAppUpdate) -> Result<Self, AppError> {
        let target = current_app_bundle().ok_or_else(|| failed("missing application bundle"))?;
        if crate::platform::bundle_short_version(&target)? != env!("CARGO_PKG_VERSION") {
            return Err(AppError::new(ErrorCode::Conflict,
                "The installed application changed. Restart Verge and check again."));
        }
        MacCodesign.verify_bundle(&target)?;
        let identity = MacCodesign.signing_identity(&target)?;
        MacCodesign.verify_bundle(&staged.staged_app)?;
        if MacCodesign.signing_identity(&staged.staged_app)? != identity {
            return Err(failed("candidate signing identity changed"));
        }
        let outcome = install_staged_application_update(
            &mut DittoArchiver::new(ProcessRunner), &mut ProcessRunner,
            &target, dir.path(), staged, current_uid(),
        )?;
        Ok(Self { target, directory: dir.keep(), version: outcome.version, identity })
    }

    pub(crate) fn launch(self) -> Result<(), AppError> {
        let executable = self.target.join("Contents/MacOS").join(APP_EXECUTABLE_NAME);
        let trial_id = self.directory.file_name().ok_or_else(|| failed("missing transaction ID"))?;
        let mut child = Command::new(&executable).env(TRIAL,trial_id).spawn();
        let ready = self.directory.join("ready");
        if let Ok(gui) = &mut child
            && healthy(gui, &ready, &self.version, WAIT).unwrap_or(false)
        {
            return fs::remove_dir_all(self.directory).map_err(failed);
        }

        fs::write(self.directory.join("stop"), b"").map_err(failed)?;
        let data = crate::daemon::data_directory()?;
        let deadline = Instant::now() + Duration::from_secs(12);
        let lock = loop {
            match SingleInstance::acquire(&data) {
                Ok(lock) => break lock,
                Err(err) if Instant::now() >= deadline => return Err(err),
                Err(_) => thread::sleep(POLL),
            }
        };
        if let Ok(mut gui) = child
            && gui.try_wait().map_err(failed)?.is_none()
        {
            gui.kill().map_err(failed)?;
            gui.wait().map_err(failed)?;
        }
        let previous = self.directory.join("previous").join(APP_BUNDLE_NAME);
        MacCodesign.verify_bundle(&previous)?;
        if MacCodesign.signing_identity(&previous)? != self.identity {
            return Err(failed("backup signature changed"));
        }
        swap_bundle(&mut DittoArchiver::new(ProcessRunner), &mut ProcessRunner,
            &self.target,&previous,current_uid())?;
        drop(lock);
        Command::new(executable).env_remove(TRIAL).spawn().map_err(failed)?;
        fs::remove_dir_all(self.directory).map_err(failed)?;
        Err(failed("new version did not start, restored previous version"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acknowledgement_must_match_the_trial_and_a_live_process() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ready");
        let mut child = Command::new("/bin/sleep").arg("4").spawn().unwrap();
        fs::write(&path, "0.2.0-beta.1").unwrap();
        assert!(!healthy(&mut child,&path,"0.2.0",POLL).unwrap());
        assert!(healthy(&mut child,&path,"0.2.0-beta.1",POLL).unwrap());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!healthy(&mut child,&path,"0.2.0-beta.1",POLL).unwrap());
    }
}
