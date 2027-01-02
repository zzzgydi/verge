use super::*;
use crate::domain::{SystemProxySettings, SystemProxyTarget};
use crate::platform::PacServer;
use std::path::Path;

#[derive(Default)]
pub(super) struct ProxySession {
    pub target: Option<SystemProxyTarget>,
    pub pac: Option<PacServer>,
    pub last_guard: Option<Instant>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub recovery_watcher: Option<Arc<crate::platform::ProxyWatchController>>,
}

impl ProxySession {
    pub(super) fn enable_and_remember<P: crate::platform::SystemProxyPlatform>(
        &self,
        proxy: &mut PlatformSystemProxy<P>,
        settings: &mut FileSettingsStore,
        target: &SystemProxyTarget,
    ) -> Result<crate::domain::SystemProxyState, AppError> {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if let Some(watcher) = &self.recovery_watcher {
            watcher.arm(target).map_err(|error| {
                AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("could not arm proxy recovery watcher: {error}"),
                )
            })?;
        }
        let result = enable_and_remember(proxy, settings, target);
        if result.is_err() {
            if !proxy.recovery_pending() {
                self.disarm_recovery_watcher();
            } else if self.target.is_some() {
                self.sync_recovery_watcher();
            }
            // A failed first rollback still needs its newly armed watcher.
        }
        result
    }

    pub(super) fn sync_recovery_watcher(&self) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if let Some(watcher) = &self.recovery_watcher {
            match &self.target {
                Some(target) => {
                    if let Err(error) = watcher.arm(target) {
                        eprintln!("[verge] failed to update proxy recovery watcher: {error}");
                    }
                }
                None => watcher.disarm(),
            }
        }
    }

    pub(super) fn disarm_recovery_watcher(&self) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if let Some(watcher) = &self.recovery_watcher {
            watcher.disarm();
        }
    }
}
impl Backend {
    pub(super) fn refresh_managed_services(&mut self) {
        if self.explicit_services {
            return;
        }
        let mut probe = MacSystemProxy::system_with_helper(
            self.config.recovery_path.clone(),
            self.config.helper_socket.clone(),
        );
        if let Ok(services) = probe.active_network_services()
            && !services.is_empty()
        {
            self.config.services.clone_from(&services);
            self.system_proxy.set_managed_services(services);
        }
    }

    pub(super) fn automatic_proxy_allowed(&mut self) -> Result<bool, AppError> {
        #[cfg(any(target_os = "linux", test))]
        if !self.config.channel.is_dev()
            && crate::platform::proxy_resume_block_path(&self.config.recovery_path)
                .try_exists()
                .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?
        {
            // The watcher may have detected the user change after the daemon died.
            // Keep the marker until a new explicit enable succeeds.
            self.settings.set_system_proxy_enabled(false)?;
            return Ok(false);
        }
        Ok(true)
    }

    /// Called only after the selected core has passed startup and health checks.
    pub(super) fn resume_system_proxy(&mut self) {
        if !should_resume_proxy(
            self.config.channel,
            self.settings.system_proxy_enabled(),
            self.engine.is_some(),
            self.proxy_session.target.is_some(),
        ) {
            return;
        }
        match self.automatic_proxy_allowed() {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                self.log_app(
                    "error",
                    format!("检查系统代理恢复状态失败: {}", error.message),
                );
                return;
            }
        }
        if let Err(error) =
            self.execute_system_proxy(SystemProxyCommand::SetEnabled { enabled: true })
        {
            self.log_app("error", format!("恢复系统代理失败: {}", error.message));
        }
    }

    pub(super) fn verify_system_proxy_port(&self, host: &str, port: u16) -> Result<(), AppError> {
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| self.runtime_unavailable())?;
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        engine.supervisor.verify_proxy_port(host, port, lang)
    }

    pub(super) fn active_system_proxy_mixed_endpoint(
        &self,
        selected: &ProfileId,
    ) -> Result<crate::domain::ProxyEndpoint, AppError> {
        let ports = self
            .profiles
            .listener_settings(selected, self.engine.is_some())?;
        let port = ports.mixed().ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "unified system proxy requires a mixed-port; save a proxy port in Network settings",
            )
        })?;
        crate::domain::ProxyEndpoint::new("127.0.0.1", port)
    }

    pub(super) fn proxy_target(
        &mut self,
        settings: &SystemProxySettings,
    ) -> Result<SystemProxyTarget, AppError> {
        if self.engine.is_none() {
            return Err(self.runtime_unavailable());
        }
        let selected = self
            .profiles
            .selected()
            .ok_or_else(|| self.runtime_unavailable())?;
        let port = self.active_system_proxy_mixed_endpoint(selected)?.port;
        settings.validate()?;
        if !settings.pac_mode {
            let _ = settings.endpoint(port)?;
        }
        self.verify_system_proxy_port(&settings.host, port)?;
        if settings.pac_mode {
            if self.proxy_session.pac.is_none() {
                self.proxy_session.pac = Some(PacServer::start(settings.render_pac(port))?);
            }
            Ok(SystemProxyTarget::Pac {
                url: self.proxy_session.pac.as_ref().unwrap().url(),
            })
        } else {
            Ok(SystemProxyTarget::Manual {
                endpoint: settings.endpoint(port)?,
                bypass: settings.effective_bypass(),
            })
        }
    }

    pub(super) fn execute_system_proxy(
        &mut self,
        command: SystemProxyCommand,
    ) -> Result<SystemProxyCommandResult, AppError> {
        let operation = match command {
            SystemProxyCommand::GetState => None,
            SystemProxyCommand::SetEnabled { enabled: true } => Some("enable"),
            SystemProxyCommand::SetEnabled { enabled: false } => Some("disable"),
            SystemProxyCommand::RecoverPending => Some("recover"),
        };
        let started = Instant::now();
        let result = self.execute_system_proxy_inner(command);
        if let Some(operation) = operation {
            self.log_app(
                "info",
                format!(
                    "System proxy {operation}: success={}, services={}, elapsed_ms={}",
                    result.is_ok(),
                    self.system_proxy.managed_services().len(),
                    started.elapsed().as_millis()
                ),
            );
        }
        result
    }

    fn execute_system_proxy_inner(
        &mut self,
        command: SystemProxyCommand,
    ) -> Result<SystemProxyCommandResult, AppError> {
        self.check_dev_request(&UiRequest::SystemProxy(command.clone()))?;
        let state = match command {
            SystemProxyCommand::SetEnabled { enabled: true } => {
                // All clients use the daemon's current saved host, mixed port and mode.
                self.refresh_managed_services();
                let settings = self.settings.get().system_proxy.clone();
                let target = self.proxy_target(&settings)?;
                let state = match self.proxy_session.enable_and_remember(
                    &mut self.system_proxy,
                    &mut self.settings,
                    &target,
                ) {
                    Ok(state) => state,
                    Err(error) => {
                        if self.proxy_session.target.is_none() {
                            self.proxy_session.pac = None;
                        }
                        return Err(error);
                    }
                };
                self.proxy_session.target = Some(target);
                self.refresh_pac_script();
                state
            }
            SystemProxyCommand::SetEnabled { enabled: false } => {
                // Persist explicit intent before cleanup. Even if restoring the OS
                // fails, the next launch must not re-enable a switch the user turned off.
                disable_and_remember(
                    &mut self.system_proxy,
                    &mut self.settings,
                    &mut self.proxy_session,
                )?
            }
            SystemProxyCommand::RecoverPending => {
                self.proxy_session.target = None;
                let state = self.system_proxy.recover_pending()?;
                self.proxy_session.pac = None;
                self.proxy_session.disarm_recovery_watcher();
                state
            }
            other => return SystemProxyCommandHandler::new(&mut self.system_proxy).execute(other),
        };
        self.proxy_session.last_guard = Some(Instant::now());
        Ok(SystemProxyCommandResult {
            state,
            summary: "System proxy updated".into(),
        })
    }

    pub(super) fn synchronize_owned_proxy(&mut self) -> Result<(), AppError> {
        if self.proxy_session.target.is_none() {
            return Ok(());
        }
        let settings = self.settings.get().system_proxy.clone();
        let next_target = self.proxy_target(&settings);
        synchronize_owned_proxy_with(&mut self.system_proxy, &mut self.proxy_session, next_target)?;
        self.refresh_pac_script();
        Ok(())
    }

    pub(super) fn refresh_pac_script(&self) {
        if let Some(server) = &self.proxy_session.pac
            && let Some(selected) = self.profiles.selected()
            && let Ok(endpoint) = self.active_system_proxy_mixed_endpoint(selected)
        {
            server.set_script(self.settings.get().system_proxy.render_pac(endpoint.port));
        }
    }

    pub(super) fn guard_system_proxy(
        &mut self,
    ) -> Option<Result<SystemProxyCommandResult, AppError>> {
        if self.optimization.verifying() {
            return None;
        }
        let settings = &self.settings.get().system_proxy;
        if !guard_due(
            settings,
            self.proxy_session.target.is_some(),
            self.engine.is_some(),
            self.proxy_session.last_guard.map(|time| time.elapsed()),
        ) {
            return None;
        }
        self.proxy_session.last_guard = Some(Instant::now());
        self.refresh_managed_services();
        let target = self.proxy_session.target.as_ref()?.clone();
        let host = self.settings.get().system_proxy.host.clone();
        let port = self
            .profiles
            .selected()
            .ok_or_else(|| self.runtime_unavailable())
            .and_then(|selected| self.active_system_proxy_mixed_endpoint(selected))
            .map(|endpoint| endpoint.port);
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        let unavailable = self.runtime_unavailable();
        let engine = self.engine.as_ref();
        let outcome = guard_system_proxy_with(&mut self.system_proxy, &target, || {
            let port = port?;
            let engine = engine.ok_or(unavailable)?;
            engine.supervisor.verify_proxy_port(&host, port, lang)
        });
        if outcome.as_ref().is_some_and(Result::is_ok) {
            self.optimization.invalidate();
        }
        outcome
    }

    /// Shared by Settings and AI. Only the proxy section changes; no login/hotkey calls.
    pub(super) fn update_system_proxy_settings(
        &mut self,
        settings: &SystemProxySettings,
    ) -> Result<(), PreferenceFailure> {
        if self.config.channel.is_dev() {
            return Err(PreferenceFailure::Rejected(
                crate::identity::dev_restriction(),
            ));
        }
        settings.validate().map_err(PreferenceFailure::Rejected)?;
        let had_pac = self.proxy_session.pac.is_some();
        let target = if self.proxy_session.target.is_some() {
            Some(
                self.proxy_target(settings)
                    .map_err(PreferenceFailure::Rejected)?,
            )
        } else {
            None
        };
        let result = save_proxy_preferences(
            &mut self.system_proxy,
            &mut self.settings,
            settings,
            target.as_ref(),
            &self.config.data_dir,
        );
        if result.is_ok() {
            self.proxy_session.target = target;
            self.proxy_session.sync_recovery_watcher();
            self.refresh_pac_script();
            self.proxy_session.last_guard = Some(Instant::now());
            if !settings.pac_mode {
                self.proxy_session.pac = None;
            }
        } else if !had_pac && !matches!(result, Err(PreferenceFailure::RecoveryFailed(_))) {
            self.proxy_session.pac = None;
        }
        result
    }

    /// Apply settings as one transaction with the native login item and proxy state.
    pub(super) fn persist_system_settings(
        &mut self,
        settings: &ApplicationSettings,
    ) -> Result<(), AppError> {
        settings.validate()?;
        if self.config.channel.is_dev() {
            if settings.launch_at_login || settings.global_hotkey.is_some() {
                return Err(crate::identity::dev_restriction());
            }
            return self.settings.update(settings.clone());
        }
        let previous = self.settings.get().clone();
        let previous_login = self
            .login_item
            .status()
            .unwrap_or_else(|_| LoginMode::from_settings(&previous));
        let login = LoginMode::from_settings(settings);
        let login_changed = login != previous_login;
        let proxy_changed =
            settings.system_proxy != previous.system_proxy && self.proxy_session.target.is_some();
        let target = if proxy_changed {
            Some(self.proxy_target(&settings.system_proxy)?)
        } else {
            None
        };
        let snapshot = if proxy_changed {
            Some(self.system_proxy.state()?)
        } else {
            None
        };
        if login_changed {
            self.login_item.set_mode(login)?;
        }
        let result = (|| {
            if let Some(target) = &target {
                self.system_proxy.configure(target)?;
            }
            self.settings.update(settings.clone())
        })();
        if let Err(mut error) = result {
            if error.code != ErrorCode::RequestTimeout
                && let Some(snapshot) = snapshot
                && let Err(rollback) = self.system_proxy.restore_snapshot(&snapshot)
            {
                write!(
                    error.message,
                    "; proxy rollback failed: {}",
                    rollback.message
                )
                .unwrap();
            }
            if login_changed && let Err(rollback) = self.login_item.set_mode(previous_login) {
                write!(
                    error.message,
                    "; login item rollback failed: {}",
                    rollback.message
                )
                .unwrap();
            }
            return Err(error);
        }
        if let Some(engine) = &mut self.engine {
            engine
                .supervisor
                .set_error_language(crate::i18n::Lang::from_code(&settings.language));
        }
        if let Some(target) = target {
            self.proxy_session.target = Some(target);
            self.proxy_session.sync_recovery_watcher();
        }
        self.refresh_pac_script();
        self.proxy_session.last_guard = Some(Instant::now());
        if settings.global_hotkey != previous.global_hotkey {
            self.queue_hotkey_sync(settings.global_hotkey.as_deref());
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) enum PreferenceFailure {
    Rejected(AppError),
    Restored(AppError),
    RecoveryFailed(AppError),
}
impl From<PreferenceFailure> for AppError {
    fn from(failure: PreferenceFailure) -> Self {
        match failure {
            PreferenceFailure::Rejected(error) => error,
            PreferenceFailure::Restored(mut error) => {
                error
                    .message
                    .push_str("; previous proxy settings restored and verified");
                error
            }
            PreferenceFailure::RecoveryFailed(mut error) => {
                error.message.push_str("; proxy settings recovery failed");
                error
            }
        }
    }
}

pub(super) fn save_proxy_preferences<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut PlatformSystemProxy<P>,
    store: &mut FileSettingsStore,
    settings: &SystemProxySettings,
    target: Option<&SystemProxyTarget>,
    directory: &Path,
) -> Result<(), PreferenceFailure> {
    settings.validate().map_err(PreferenceFailure::Rejected)?;
    let previous = store.get().clone();
    let saved_enabled = store.system_proxy_enabled();
    let persisted = FileSettingsStore::open(directory).map_err(PreferenceFailure::Rejected)?;
    if persisted.get() != &previous || persisted.system_proxy_enabled() != saved_enabled {
        return Err(PreferenceFailure::Rejected(AppError::new(
            ErrorCode::Conflict,
            "Saved proxy preferences changed",
        )));
    }
    let snapshot = target
        .map(|_| proxy.state())
        .transpose()
        .map_err(PreferenceFailure::Rejected)?;
    let mut next = previous.clone();
    *next.system_proxy = settings.clone();
    let result = (|| {
        if let Some(target) = target {
            proxy.configure(target)?;
            if !target.matches(&proxy.state()?) {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "Proxy settings verification failed",
                ));
            }
        }
        store.update(next.clone())?;
        let saved = FileSettingsStore::open(directory)?;
        if saved.get() != &next || saved.system_proxy_enabled() != saved_enabled {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Saved proxy preferences verification failed",
            ));
        }
        Ok(())
    })();
    if let Err(error) = result {
        // A timed-out proxy request may still commit. No settings were saved yet.
        if error.code == ErrorCode::RequestTimeout {
            return Err(PreferenceFailure::Rejected(error));
        }
        // Attempt both recoveries even when one fails. Existing recovery records stay intact.
        let disk = if store.get() != &previous {
            store.update(previous.clone())
        } else {
            Ok(())
        };
        let system = snapshot
            .as_ref()
            .map(|state| proxy.restore_snapshot(state))
            .transpose();
        let verified = disk.is_ok()
            && system.is_ok()
            && FileSettingsStore::open(directory).is_ok_and(|saved| {
                saved.get() == &previous && saved.system_proxy_enabled() == saved_enabled
            })
            && snapshot
                .as_ref()
                .is_none_or(|state| proxy.state().is_ok_and(|actual| actual == *state));
        return Err(if verified {
            PreferenceFailure::Restored(error)
        } else {
            PreferenceFailure::RecoveryFailed(error)
        });
    }
    Ok(())
}

fn should_resume_proxy(
    channel: crate::identity::AppChannel,
    enabled: bool,
    running: bool,
    owned: bool,
) -> bool {
    !channel.is_dev() && enabled && running && !owned
}

fn enable_and_remember<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut PlatformSystemProxy<P>,
    settings: &mut FileSettingsStore,
    target: &SystemProxyTarget,
) -> Result<crate::domain::SystemProxyState, AppError> {
    let had_recovery = proxy.recovery_pending();
    let (previous, state) = proxy.configure_with_snapshot(target)?;
    if let Err(mut error) = settings.set_system_proxy_enabled(true) {
        // Restore the exact prior state for an existing session, or release the
        // recovery snapshot created by a first enable that could not be saved.
        let rollback = if had_recovery {
            proxy.restore_snapshot(&previous)
        } else {
            proxy.recover_pending().map(|_| ())
        };
        if let Err(rollback) = rollback {
            write!(
                error.message,
                "; proxy recovery failed: {}",
                rollback.message
            )
            .unwrap();
        }
        return Err(error);
    }
    Ok(state)
}

pub(super) fn disable_and_remember<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut PlatformSystemProxy<P>,
    settings: &mut FileSettingsStore,
    session: &mut ProxySession,
) -> Result<crate::domain::SystemProxyState, AppError> {
    settings.set_system_proxy_enabled(false)?;
    // Stop ownership before restoring, so a later guard tick cannot re-enable.
    session.target = None;
    let state = proxy.disable()?;
    session.pac = None;
    session.disarm_recovery_watcher();
    Ok(state)
}

fn synchronize_owned_proxy_with<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut PlatformSystemProxy<P>,
    session: &mut ProxySession,
    next_target: Result<SystemProxyTarget, AppError>,
) -> Result<(), AppError> {
    let Some(previous) = session.target.clone() else {
        return Ok(());
    };
    let result: Result<(), AppError> = (|| {
        let target = next_target?;
        if target != previous {
            proxy.configure(&target)?;
        }
        session.target = Some(target);
        session.sync_recovery_watcher();
        Ok(())
    })();
    if let Err(mut error) = result {
        // The core has already committed its new listeners or failed verification.
        // Do not write a conflicting port or keep guarding an obsolete one; restore
        // the user's pre-Verge system proxy settings instead.
        session.target = None;
        if error.code == ErrorCode::RequestTimeout {
            return Err(error);
        }
        if let Err(restore) = proxy.disable() {
            write!(
                error.message,
                "; proxy recovery failed: {}",
                restore.message
            )
            .unwrap();
        } else {
            session.disarm_recovery_watcher();
        }
        session.pac = None;
        return Err(error);
    }
    Ok(())
}

fn guard_system_proxy_with<P: crate::platform::SystemProxyPlatform>(
    proxy: &mut PlatformSystemProxy<P>,
    target: &SystemProxyTarget,
    verify_port: impl FnOnce() -> Result<(), AppError>,
) -> Option<Result<SystemProxyCommandResult, AppError>> {
    let state = match proxy.state() {
        Ok(state) => state,
        Err(error) => return Some(Err(error)),
    };
    if target.matches(&state) {
        return None;
    }
    if let Err(error) = verify_port() {
        return Some(Err(error));
    }
    Some(
        proxy
            .configure(target)
            .map(|state| SystemProxyCommandResult {
                state,
                summary: "System proxy restored by guard".into(),
            }),
    )
}

fn guard_due(
    settings: &SystemProxySettings,
    owned: bool,
    running: bool,
    elapsed: Option<Duration>,
) -> bool {
    settings.guard_enabled
        && owned
        && running
        && elapsed
            .is_none_or(|elapsed| elapsed >= Duration::from_secs(settings.guard_interval_secs))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        AutoProxyState, ProxyProtocolState, SystemProxyServiceState, SystemProxyState,
    };
    use crate::platform::SystemProxyPlatform;
    use std::sync::Mutex;

    struct FakeProxy {
        current: SystemProxyState,
        recovery: Option<SystemProxyState>,
        fail_configure: bool,
        fail_disable: bool,
        fail_restore: bool,
        ignore_configure: bool,
        fail_after_configure: Option<ErrorCode>,
        sabotage_settings: Option<PathBuf>,
    }
    struct TestProxy(Arc<Mutex<FakeProxy>>);
    impl SystemProxyPlatform for TestProxy {
        fn configure(
            &mut self,
            _: &[String],
            target: &SystemProxyTarget,
        ) -> Result<SystemProxyState, AppError> {
            let mut p = self.0.lock().unwrap();
            if p.fail_configure {
                return Err(AppError::new(ErrorCode::PlatformFailed, "configure failed"));
            }
            if p.ignore_configure {
                return Ok(p.current.clone());
            }
            if p.recovery.is_none() {
                p.recovery = Some(p.current.clone());
            }
            let s = &mut p.current.services[0];
            match target {
                SystemProxyTarget::Manual { endpoint, bypass } => {
                    for protocol in [&mut s.web, &mut s.secure_web, &mut s.socks] {
                        *protocol = ProxyProtocolState {
                            enabled: true,
                            endpoint: endpoint.clone(),
                        };
                    }
                    s.auto_proxy.enabled = false;
                    s.bypass = bypass.clone();
                }
                SystemProxyTarget::Pac { url } => {
                    s.web.enabled = false;
                    s.secure_web.enabled = false;
                    s.socks.enabled = false;
                    s.auto_proxy = AutoProxyState {
                        enabled: true,
                        url: Some(url.clone()),
                    };
                }
            }
            p.current.recovery_pending = true;
            if let Some(path) = &p.sabotage_settings {
                fs::rename(path, path.with_extension("saved-test")).unwrap();
                fs::create_dir(path).unwrap();
            }
            if let Some(code) = p.fail_after_configure {
                return Err(AppError::new(code, "partial configure failure"));
            }
            Ok(p.current.clone())
        }
        fn state(&mut self, _: &[String]) -> Result<SystemProxyState, AppError> {
            Ok(self.0.lock().unwrap().current.clone())
        }
        fn recovery_pending(&self) -> bool {
            self.0.lock().unwrap().recovery.is_some()
        }
        fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
            let mut proxy = self.0.lock().unwrap();
            if proxy.fail_restore {
                return Err(AppError::new(ErrorCode::PlatformFailed, "restore failed"));
            }
            proxy.current = state.clone();
            if let Some(path) = proxy.sabotage_settings.take() {
                fs::remove_dir(&path).unwrap();
                fs::rename(path.with_extension("saved-test"), path).unwrap();
            }
            Ok(())
        }
        fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
            let mut p = self.0.lock().unwrap();
            if let Some(old) = p.recovery.take() {
                p.current = old;
            }
            Ok(p.current.clone())
        }
        fn disable(&mut self, _: &[String]) -> Result<SystemProxyState, AppError> {
            if self.0.lock().unwrap().fail_disable {
                return Err(AppError::new(ErrorCode::PlatformFailed, "disable failed"));
            }
            self.recover_pending()
        }
        fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
            unreachable!()
        }
    }
    fn fake_proxy() -> (PlatformSystemProxy<TestProxy>, Arc<Mutex<FakeProxy>>) {
        let protocol = ProxyProtocolState {
            enabled: false,
            endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 8080).unwrap(),
        };
        let state = Arc::new(Mutex::new(FakeProxy {
            current: SystemProxyState {
                services: vec![SystemProxyServiceState {
                    service: "Wi-Fi".into(),
                    web: protocol.clone(),
                    secure_web: protocol.clone(),
                    socks: protocol,
                    auto_proxy: AutoProxyState {
                        enabled: false,
                        url: None,
                    },
                    bypass: vec![],
                }],
                recovery_pending: false,
            },
            recovery: None,
            fail_configure: false,
            fail_disable: false,
            fail_restore: false,
            ignore_configure: false,
            fail_after_configure: None,
            sabotage_settings: None,
        }));
        (
            PlatformSystemProxy::new(TestProxy(state.clone()), vec!["Wi-Fi".into()]).unwrap(),
            state,
        )
    }

    #[test]
    fn unconfirmed_proxy_write_skips_preferences_rollback_and_preserves_recovery() {
        let dir = crate::config::tests::TestDir::new("proxy-preferences-timeout");
        let mut settings = FileSettingsStore::open(&dir.0).unwrap();
        let (mut proxy, state) = fake_proxy();
        let target = SystemProxyTarget::Manual {
            endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 8080).unwrap(),
            bypass: vec![],
        };
        let previous = settings.get().clone();
        let mut next = (*previous.system_proxy).clone();
        next.guard_enabled = true;
        state.lock().unwrap().fail_after_configure = Some(ErrorCode::RequestTimeout);
        let result =
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0);
        assert!(
            matches!(result, Err(PreferenceFailure::Rejected(e)) if e.code == ErrorCode::RequestTimeout)
        );
        assert!(target.matches(&proxy.state().unwrap()));
        assert!(proxy.recovery_pending());
        assert_eq!(settings.get(), &previous);
    }

    #[test]
    fn proxy_preference_changes_apply_persist_verify_and_restore() {
        let dir = crate::config::tests::TestDir::new("ai-proxy-preferences");
        let mut settings = FileSettingsStore::open(&dir.0).unwrap();
        let (mut proxy, state) = fake_proxy();
        let old_target = SystemProxyTarget::Manual {
            endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: settings.get().system_proxy.effective_bypass(),
        };
        enable_and_remember(&mut proxy, &mut settings, &old_target).unwrap();
        let mut next = (*settings.get().system_proxy).clone();
        next.bypass.push("*.example.com".into());
        next.guard_enabled = true;
        next.guard_interval_secs = 12;
        let target = SystemProxyTarget::Manual {
            endpoint: next.endpoint(7897).unwrap(),
            bypass: next.effective_bypass(),
        };
        save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0).unwrap();
        assert!(target.matches(&proxy.state().unwrap()));
        assert_eq!(
            *FileSettingsStore::open(&dir.0).unwrap().get().system_proxy,
            next
        );
        assert!(settings.system_proxy_enabled());
        // PAC and manual targets use the same verified platform transaction.
        next.pac_mode = true;
        let pac = SystemProxyTarget::Pac {
            url: "http://127.0.0.1:30000/proxy.pac".into(),
        };
        save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&pac), &dir.0).unwrap();
        assert!(pac.matches(&proxy.state().unwrap()));
        let previous_state = proxy.state().unwrap();
        let previous_settings = settings.get().clone();
        next.pac_mode = false;
        state.lock().unwrap().ignore_configure = true;
        assert!(matches!(
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0),
            Err(PreferenceFailure::Restored(_))
        ));
        assert_eq!(proxy.state().unwrap(), previous_state);
        assert_eq!(settings.get(), &previous_settings);
        state.lock().unwrap().ignore_configure = false;
        state.lock().unwrap().fail_after_configure = Some(ErrorCode::PlatformFailed);
        assert!(matches!(
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0),
            Err(PreferenceFailure::Restored(_))
        ));
        assert_eq!(proxy.state().unwrap(), previous_state);
        state.lock().unwrap().fail_after_configure = None;
        state.lock().unwrap().sabotage_settings =
            Some(crate::config::DataPaths::new(&dir.0).settings_file());
        assert!(matches!(
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0),
            Err(PreferenceFailure::Restored(_))
        ));
        assert_eq!(proxy.state().unwrap(), previous_state);
        assert_eq!(
            FileSettingsStore::open(&dir.0).unwrap().get(),
            &previous_settings
        );
        // Unreadable settings fail before changing OS state.
        fs::rename(
            crate::config::DataPaths::new(&dir.0).settings_file(),
            dir.0.join("saved-settings.json"),
        )
        .unwrap();
        {
            let sf = crate::config::DataPaths::new(&dir.0).settings_file();
            fs::create_dir_all(sf.parent().unwrap()).unwrap();
            fs::create_dir(&sf).unwrap();
        }
        assert!(
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0)
                .is_err()
        );
        assert_eq!(proxy.state().unwrap(), previous_state);
        assert_eq!(settings.get(), &previous_settings);
        fs::remove_dir(crate::config::DataPaths::new(&dir.0).settings_file()).unwrap();
        fs::rename(
            dir.0.join("saved-settings.json"),
            crate::config::DataPaths::new(&dir.0).settings_file(),
        )
        .unwrap();
        state.lock().unwrap().fail_restore = true;
        state.lock().unwrap().ignore_configure = true;
        assert!(matches!(
            save_proxy_preferences(&mut proxy, &mut settings, &next, Some(&target), &dir.0),
            Err(PreferenceFailure::RecoveryFailed(_))
        ));
        assert!(proxy.recovery_pending());
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn watcher_arm_failure_prevents_first_native_write() {
        let dir = crate::config::tests::TestDir::new("proxy-arm-failure");
        let mut settings = FileSettingsStore::open(&dir.0).unwrap();
        let (mut proxy, _) = fake_proxy();
        let watcher = crate::platform::ProxyWatchController::new(dir.0.join("absent.json"));
        // No record exists. Ending the session makes arm fail without spawning a child.
        watcher.handle_session_end();
        let session = ProxySession {
            recovery_watcher: Some(Arc::new(watcher)),
            ..Default::default()
        };
        let target = SystemProxyTarget::Pac {
            url: "http://localhost/verge.pac".into(),
        };
        assert!(
            session
                .enable_and_remember(&mut proxy, &mut settings, &target)
                .is_err()
        );
        assert!(!proxy.recovery_pending());
        assert!(!settings.system_proxy_enabled());
    }

    #[test]
    fn user_takeover_overrides_saved_enable_across_restarts() {
        let (mut backend, directory) = super::super::tests::test_backend("proxy-takeover");
        backend.settings.set_system_proxy_enabled(true).unwrap();
        let marker = crate::platform::proxy_resume_block_path(&backend.config.recovery_path);
        fs::write(&marker, []).unwrap();
        assert!(!backend.automatic_proxy_allowed().unwrap());
        backend.settings = FileSettingsStore::open(&directory).unwrap();
        assert!(!backend.settings.system_proxy_enabled());
        assert!(!backend.automatic_proxy_allowed().unwrap());
        fs::remove_file(marker).unwrap();
        assert!(backend.automatic_proxy_allowed().unwrap());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn proxy_switch_is_remembered_across_cleanup_and_reopen() {
        use crate::identity::AppChannel;
        for target in [
            SystemProxyTarget::Manual {
                endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                bypass: vec![],
            },
            SystemProxyTarget::Pac {
                url: "http://127.0.0.1:30000/proxy.pac".into(),
            },
        ] {
            let dir = crate::config::tests::TestDir::new("proxy-restart");
            let mut settings = FileSettingsStore::open(&dir.0).unwrap();
            let (mut proxy, _) = fake_proxy();
            enable_and_remember(&mut proxy, &mut settings, &target).unwrap();
            assert!(target.matches(&proxy.state().unwrap()));
            // The lifecycle restores OS settings on shutdown without erasing intent.
            proxy.recover_pending().unwrap();
            assert!(!proxy.state().unwrap().unified_enabled());
            let mut settings = FileSettingsStore::open(&dir.0).unwrap();
            assert!(settings.system_proxy_enabled());
            assert!(should_resume_proxy(
                AppChannel::Stable,
                settings.system_proxy_enabled(),
                true,
                false
            ));
            assert!(!should_resume_proxy(AppChannel::Stable, true, false, false));
            assert!(!should_resume_proxy(AppChannel::Dev, true, true, false));
            assert!(!should_resume_proxy(AppChannel::Stable, true, true, true));
            enable_and_remember(&mut proxy, &mut settings, &target).unwrap();
            let mut session = ProxySession {
                target: Some(target),
                ..Default::default()
            };
            disable_and_remember(&mut proxy, &mut settings, &mut session).unwrap();
            assert!(session.target.is_none());
            assert!(
                !FileSettingsStore::open(&dir.0)
                    .unwrap()
                    .system_proxy_enabled()
            );
            assert!(!should_resume_proxy(AppChannel::Stable, false, true, false));
        }
    }

    #[test]
    fn proxy_enable_failures_roll_back_and_failed_disable_stays_off_next_launch() {
        let dir = crate::config::tests::TestDir::new("proxy-switch-failures");
        let mut settings = FileSettingsStore::open(&dir.0).unwrap();
        let (mut proxy, state) = fake_proxy();
        let target = SystemProxyTarget::Pac {
            url: "http://127.0.0.1:30000/proxy.pac".into(),
        };
        state.lock().unwrap().fail_configure = true;
        assert!(enable_and_remember(&mut proxy, &mut settings, &target).is_err());
        assert!(!settings.system_proxy_enabled());
        state.lock().unwrap().fail_configure = false;
        {
            let sf = crate::config::DataPaths::new(&dir.0).settings_file();
            fs::create_dir_all(sf.parent().unwrap()).unwrap();
            fs::create_dir(&sf).unwrap();
        }
        assert!(enable_and_remember(&mut proxy, &mut settings, &target).is_err());
        assert!(!proxy.state().unwrap().unified_enabled());
        assert!(!proxy.recovery_pending());
        assert!(!settings.system_proxy_enabled());
        fs::remove_dir(crate::config::DataPaths::new(&dir.0).settings_file()).unwrap();
        enable_and_remember(&mut proxy, &mut settings, &target).unwrap();
        state.lock().unwrap().fail_disable = true;
        let mut session = ProxySession {
            target: Some(target),
            ..Default::default()
        };
        assert!(disable_and_remember(&mut proxy, &mut settings, &mut session).is_err());
        assert!(session.target.is_none());
        assert!(
            !FileSettingsStore::open(&dir.0)
                .unwrap()
                .system_proxy_enabled()
        );
    }

    #[test]
    fn proxy_preferences_persist_without_enabling_proxy_or_requiring_a_profile() {
        let (mut backend, directory) = super::super::tests::test_backend("proxy-preferences");
        let mut settings = backend.settings.get().clone();
        settings.system_proxy.host = "localhost".into();
        settings.system_proxy.guard_enabled = true;
        settings.system_proxy.guard_interval_secs = 12;
        settings.system_proxy.bypass = vec!["example.com".into()];
        backend.persist_system_settings(&settings).unwrap();
        assert_eq!(backend.settings.get(), &settings);
        assert!(backend.proxy_session.target.is_none());
        assert!(backend.proxy_session.pac.is_none());
        assert!(!backend.config.recovery_path.exists());
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings::default(),
            })
            .unwrap();
        assert_eq!(backend.settings.get().system_proxy, settings.system_proxy);
        let mut invalid = settings.clone();
        invalid.system_proxy.guard_interval_secs = 0;
        assert!(backend.persist_system_settings(&invalid).is_err());
        assert_eq!(backend.settings.get(), &settings);
        drop(backend);
        let store = crate::config::FileSettingsStore::open(&directory).unwrap();
        assert_eq!(store.get(), &settings);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn guard_requires_explicit_ownership_running_core_and_elapsed_interval() {
        let mut settings = SystemProxySettings {
            guard_enabled: true,
            ..Default::default()
        };
        assert!(guard_due(
            &settings,
            true,
            true,
            Some(Duration::from_secs(30))
        ));
        assert!(!guard_due(
            &settings,
            true,
            true,
            Some(Duration::from_secs(29))
        ));
        assert!(!guard_due(&settings, false, true, None));
        assert!(!guard_due(&settings, true, false, None));
        settings.guard_enabled = false;
        assert!(!guard_due(&settings, true, true, None));
    }

    #[test]
    fn port_conflict_preserves_original_proxy_across_enable_resume_sync_and_guard() {
        // Pre-existing user system proxy that Verge must preserve whenever a port conflict occurs.
        let (mut proxy, state) = fake_proxy();
        let original_endpoint = crate::domain::ProxyEndpoint::new("10.0.0.2", 3128).unwrap();
        {
            let mut guard = state.lock().unwrap();
            let service = &mut guard.current.services[0];
            service.web = ProxyProtocolState {
                enabled: true,
                endpoint: original_endpoint.clone(),
            };
            service.secure_web = ProxyProtocolState {
                enabled: true,
                endpoint: original_endpoint,
            };
        }
        let original_state = proxy.state().unwrap();

        // 1. Config switch (`synchronize_owned_proxy_with`) on occupied port restores pre-Verge proxy.
        let mut settings =
            FileSettingsStore::open(&crate::config::tests::TestDir::new("proxy-conflict-sync").0)
                .unwrap();
        let initial_target = SystemProxyTarget::Manual {
            endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec![],
        };
        enable_and_remember(&mut proxy, &mut settings, &initial_target).unwrap();
        assert!(initial_target.matches(&proxy.state().unwrap()));
        let mut session = ProxySession {
            target: Some(initial_target.clone()),
            ..Default::default()
        };
        let conflict = AppError::new(
            ErrorCode::Conflict,
            "Proxy port 7898 is already in use by python.exe (PID 4321). Close the occupying program or change the proxy port in Settings → Network.",
        );
        let sync_err =
            synchronize_owned_proxy_with(&mut proxy, &mut session, Err(conflict.clone()))
                .unwrap_err();
        assert_eq!(sync_err.code, ErrorCode::Conflict);
        assert!(sync_err.message.contains("7898"));
        assert!(session.target.is_none());
        assert_eq!(proxy.state().unwrap(), original_state);

        // 2. Guard (`guard_system_proxy_with`) refuses to overwrite OS proxy when port verification fails.
        let guard_err = guard_system_proxy_with(&mut proxy, &initial_target, || Err(conflict))
            .expect("guard should report verification error")
            .unwrap_err();
        assert_eq!(guard_err.code, ErrorCode::Conflict);
        assert_eq!(proxy.state().unwrap(), original_state);
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn backend_enable_and_resume_reject_occupied_mixed_port_without_mutating_proxy_or_port() {
        let (mut backend, directory) = super::super::tests::test_backend("proxy-port-occupied");
        let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupant.local_addr().unwrap().port();

        let id = ProfileId::parse("conflict").unwrap();
        let profile = Profile::new(
            id.clone(),
            "Conflict",
            crate::domain::ProfileSource::Local,
            crate::domain::UpdatePolicy::Manual,
            100,
            None,
        )
        .unwrap();
        backend
            .profiles
            .import(
                profile,
                &format!("mixed-port: {occupied_port}\nmode: rule\n"),
            )
            .unwrap();
        backend.profiles.select(&id).unwrap();

        let runtime_path = directory.join("runtime-config.yaml");
        fs::write(
            &runtime_path,
            format!("mixed-port: {occupied_port}\nmode: rule\n"),
        )
        .unwrap();
        fs::write(&backend.config.binary, b"fixture").unwrap();
        let mut supervisor = CoreSupervisor::new(
            MihomoConfig {
                binary: backend.config.binary.clone(),
                working_dir: directory.clone(),
                controller: backend.config.controller,
                secret: backend.config.secret.clone(),
                max_restarts: 0,
                restart_backoff: Duration::from_millis(1),
                stop_timeout: Duration::from_millis(1),
                log_capacity: 8,
            },
            runtime_path,
        )
        .unwrap();
        // Simulate a running Mihomo whose PID differs from the independent process holding `occupied_port`.
        let self_pid = std::process::id();
        let other_pid = if self_pid == u32::MAX {
            self_pid - 1
        } else {
            self_pid + 1
        };
        // Set supervisor to a distinct Running PID via the test helper.
        supervisor.set_test_running_pid(other_pid);
        backend.engine = Some(Engine {
            supervisor,
            runtime: MihomoRuntime::new(
                MihomoClient::new(
                    TcpControllerTransport::new(
                        backend.config.controller,
                        &backend.config.secret,
                        Duration::from_secs(1),
                    )
                    .unwrap(),
                ),
                backend.config.controller,
                backend.config.secret.clone(),
                RealtimeOptions::default(),
            )
            .unwrap(),
        });

        // 1. Manual enable (Manual and PAC) must fail before touching OS proxy or starting PAC.
        let err = backend
            .execute_system_proxy(SystemProxyCommand::SetEnabled { enabled: true })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert!(
            err.message.contains(&occupied_port.to_string()),
            "{}",
            err.message
        );
        assert!(
            err.message.contains(&self_pid.to_string()),
            "{}",
            err.message
        );
        assert!(backend.proxy_session.target.is_none());
        assert!(backend.proxy_session.pac.is_none());
        assert!(!backend.settings.system_proxy_enabled());
        assert!(!backend.config.recovery_path.exists());
        assert_eq!(
            backend.profiles.network_settings().unwrap().mixed_port,
            occupied_port,
            "Verge must not auto-change mixed-port on conflict"
        );

        // PAC mode is also rejected before starting PacServer.
        let mut pac_settings = (*backend.settings.get().system_proxy).clone();
        pac_settings.pac_mode = true;
        let pac_err = backend.proxy_target(&pac_settings).unwrap_err();
        assert_eq!(pac_err.code, ErrorCode::Conflict);
        assert!(backend.proxy_session.pac.is_none());

        // 2. Auto-resume (`resume_system_proxy`) refuses to enable and leaves recovery/session untouched.
        backend.settings.set_system_proxy_enabled(true).unwrap();
        backend.resume_system_proxy();
        assert!(backend.proxy_session.target.is_none());
        assert!(!backend.config.recovery_path.exists());
        assert!(
            backend
                .app_log_buffer
                .iter()
                .any(|log| log.level == "error" && log.payload.contains(&occupied_port.to_string()))
        );

        // 3. When the supervised PID actually owns `occupied_port`, `proxy_target` succeeds.
        backend
            .engine
            .as_mut()
            .unwrap()
            .supervisor
            .set_test_running_pid(self_pid);
        let manual_settings = (*backend.settings.get().system_proxy).clone();
        let target = backend.proxy_target(&manual_settings).unwrap();
        assert_eq!(
            target,
            SystemProxyTarget::Manual {
                endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", occupied_port).unwrap(),
                bypass: manual_settings.effective_bypass(),
            }
        );

        drop(occupant);
        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn active_proxy_sync_uses_committed_runtime_port_without_rerunning_js() {
        let (mut backend, dir) = super::super::tests::test_backend("proxy-committed-port");
        let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupant.local_addr().unwrap().port();
        let id = ProfileId::parse("js").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    id.clone(),
                    "JS",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 19999\nmode: rule\n",
            )
            .unwrap();
        backend.profiles.select(&id).unwrap();
        backend.profiles.set_profile_merge_yaml(&id, "version: 1\nsteps:\n  - id: b\n    name: B\n    op: js\n    with:\n      code: |\n        function main(){throw new Error('rerun')}\n").unwrap();
        let rt = backend.profiles.runtime_config_path();
        fs::create_dir_all(rt.parent().unwrap()).unwrap();
        fs::write(&rt, format!("mixed-port: {port}\nmode: rule\n")).unwrap();
        assert!(backend.profiles.system_proxy_mixed_endpoint(&id).is_err());
        fs::write(&backend.config.binary, b"fixture").unwrap();
        let mut sup = CoreSupervisor::new(
            MihomoConfig {
                binary: backend.config.binary.clone(),
                working_dir: dir.clone(),
                controller: backend.config.controller,
                secret: backend.config.secret.clone(),
                max_restarts: 0,
                restart_backoff: Duration::from_millis(1),
                stop_timeout: Duration::from_millis(1),
                log_capacity: 8,
            },
            rt.clone(),
        )
        .unwrap();
        sup.set_test_running_pid(std::process::id());
        backend.engine = Some(Engine {
            supervisor: sup,
            runtime: MihomoRuntime::new(
                MihomoClient::new(
                    TcpControllerTransport::new(
                        backend.config.controller,
                        &backend.config.secret,
                        Duration::from_secs(1),
                    )
                    .unwrap(),
                ),
                backend.config.controller,
                backend.config.secret.clone(),
                RealtimeOptions::default(),
            )
            .unwrap(),
        });
        let settings = (*backend.settings.get().system_proxy).clone();
        assert_eq!(
            backend.proxy_target(&settings).unwrap(),
            SystemProxyTarget::Manual {
                endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", port).unwrap(),
                bypass: settings.effective_bypass()
            }
        );
        fs::write(&rt, "port: 7890\nmode: rule\n").unwrap();
        assert_eq!(
            backend.proxy_target(&settings).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
        drop((occupant, backend));
        let _ = fs::remove_dir_all(dir);
    }
}
