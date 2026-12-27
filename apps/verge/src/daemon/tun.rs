use super::*;
use crate::{
    application::{CoreControl as _, RuntimeControl as _},
    domain::{NetworkSettings, ProxyGroup, ProxySnapshot, RunMode, RuntimeCommandResult},
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct RuntimeBaseline {
    mode: RunMode,
    network: NetworkSettings,
    groups: Vec<ProxyGroup>,
}

impl RuntimeBaseline {
    fn new(mode: RunMode, network: NetworkSettings, snapshot: ProxySnapshot) -> Self {
        let mut groups: Vec<_> = snapshot
            .groups
            .into_iter()
            .filter(|group| group.kind.eq_ignore_ascii_case("selector"))
            .collect();
        groups.sort_by(|left, right| left.name.cmp(&right.name));
        Self {
            mode,
            network,
            groups,
        }
    }
}

fn runtime_matches(engine: &mut Engine, baseline: &RuntimeBaseline) -> Result<(), AppError> {
    let current = RuntimeBaseline::new(
        engine.runtime.mode()?,
        engine.runtime.network_settings()?,
        engine.runtime.proxy_groups()?,
    );
    if current == *baseline {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::Conflict, "Runtime changed"))
    }
}

fn restore_selections(engine: &mut Engine, baseline: &RuntimeBaseline) -> Result<(), AppError> {
    engine.runtime.set_mode(baseline.mode)?;
    for group in &baseline.groups {
        if let Some(node) = &group.selected {
            engine.runtime.select_proxy(&group.name, node)?;
        }
    }
    runtime_matches(engine, baseline)
}

fn localize_tun_config_error(lang: crate::i18n::Lang, error: AppError) -> AppError {
    if error.code != ErrorCode::ValidationFailed {
        return error;
    }
    for key in ["tun.error.dns_required", "tun.error.fake_ip_range"] {
        if error.message == crate::i18n::tr(crate::i18n::Lang::ZhCn, key)
            || error.message == crate::i18n::tr(crate::i18n::Lang::En, key)
        {
            return AppError::new(error.code, crate::i18n::tr(lang, key));
        }
    }
    error
}

impl Backend {
    pub(super) fn set_tun_network(
        &mut self,
        settings: &NetworkSettings,
    ) -> Result<RuntimeCommandResult, AppError> {
        if self.config.channel.is_dev() && settings.tun_enabled {
            return Err(crate::identity::dev_restriction());
        }
        // Turning off must remain possible when the controller is already dead.
        if !settings.tun_enabled && self.tun_lease.is_some() {
            self.disable_tun()?;
        } else {
            let engine = self
                .engine
                .as_mut()
                .ok_or_else(|| AppError::new(ErrorCode::CoreUnavailable, "Core is not running"))?;
            let current = engine.runtime.network_settings()?;
            if settings.tun_enabled && self.tun_lease.is_none() {
                self.enable_tun(settings)?;
            } else if settings != &current {
                if self.tun_lease.is_some() {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Disable TUN before changing DNS or IPv6",
                    ));
                }
                engine.runtime.set_network_settings(settings)?;
            }
        }
        let actual_result = self
            .engine
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorCode::CoreUnavailable, "Core is not running"))?
            .runtime
            .network_settings();
        let actual = match actual_result {
            Ok(actual) if actual.tun_enabled == settings.tun_enabled => actual,
            result => {
                if self.tun_lease.is_some() {
                    let _ = self.disable_tun();
                }
                return Err(result.err().unwrap_or_else(|| {
                    AppError::new(ErrorCode::PlatformFailed, "TUN state verification failed")
                }));
            }
        };
        Ok(RuntimeCommandResult {
            output: RuntimeCommandOutput::NetworkSettings(actual),
            summary: "Network settings changed and verified".into(),
        })
    }

    fn tun_baseline(&mut self) -> Result<RuntimeBaseline, AppError> {
        let engine = self
            .engine
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorCode::CoreUnavailable, "Core is not running"))?;
        Ok(RuntimeBaseline::new(
            engine.runtime.mode()?,
            engine.runtime.network_settings()?,
            engine.runtime.proxy_groups()?,
        ))
    }

    fn enable_tun(&mut self, settings: &NetworkSettings) -> Result<(), AppError> {
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        match self.helper_status() {
            crate::domain::HelperStatus::Ready { .. } => {}
            crate::domain::HelperStatus::NotInstalled => {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    crate::i18n::tr(lang, "tun.error.helper_not_installed"),
                ));
            }
            crate::domain::HelperStatus::Incompatible { message } => {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    crate::i18n::fmt(
                        lang,
                        "tun.error.helper_incompatible",
                        &[("message", &message)],
                    ),
                ));
            }
        }
        let selected = self
            .profiles
            .selected()
            .cloned()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Select a profile first"))?;
        let mut baseline = self.tun_baseline()?;
        if settings.ipv6_enabled != baseline.network.ipv6_enabled
            || settings.dns_enabled != baseline.network.dns_enabled
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Save DNS and IPv6 settings before enabling TUN",
            ));
        }
        let path = self.config.data_dir.join("profiles/runtime-config.yaml");
        let previous = self.profiles.runtime_bytes()?;
        let probe_device = if cfg!(windows) { "Verge" } else { "utun0" };
        // Compile and validate all constraints before asking the helper for a device.
        self.profiles
            .set_tun_device(Some((probe_device.into(), settings.ipv6_enabled)));
        let candidate = self.profiles.yaml(&selected).and_then(|yaml| {
            self.profiles.prepare_runtime_candidate(
                &selected,
                &yaml,
                self.config.controller,
                &self.config.secret,
            )
        });
        self.profiles.set_tun_device(None);
        let candidate = candidate.map_err(|error| localize_tun_config_error(lang, error))?;
        self.engine
            .as_ref()
            .unwrap()
            .supervisor
            .validate_candidate(candidate.path())?;

        #[cfg(windows)]
        let (lease, applied) = {
            let helper_pipe = self.config.helper_socket.clone();
            let lease = crate::platform::TunLease::managed_marker("Verge");
            self.profiles
                .set_tun_device(Some((lease.device.clone(), settings.ipv6_enabled)));
            baseline.network.tun_enabled = true;
            let applied = (|| {
                let candidate = self.profiles.materialize_runtime(
                    &selected,
                    self.config.controller,
                    &self.config.secret,
                )?;
                let engine = self.engine.as_mut().unwrap();
                engine.supervisor.set_managed_helper_pipe(Some(helper_pipe));
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(8));
                core.validate_candidate(&candidate)?;
                core.apply_config(&candidate)?;
                let deadline = Instant::now() + Duration::from_secs(8);
                let mut last_tun_error: Option<AppError> = None;
                loop {
                    if !matches!(
                        engine.supervisor.state(),
                        crate::mihomo::SupervisorState::Running { .. }
                    ) {
                        return Err(AppError::new(
                            ErrorCode::CoreUnavailable,
                            "Elevated Mihomo core exited before becoming healthy",
                        ));
                    }
                    if engine.runtime.version().is_ok() {
                        // On Windows, Mihomo starts its REST controller before Wintun finishes
                        // binding the TUN adapter (~300ms); wait for both TUN readiness and
                        // proxy port PID ownership (against the helper-managed core PID) before
                        // checking the runtime baseline.
                        match engine.runtime.verify_tun(&lease.device) {
                            Ok(()) => match engine.supervisor.health(Duration::from_millis(250)) {
                                Ok(_) => break,
                                Err(err) if err.code == ErrorCode::Conflict => return Err(err),
                                Err(err) => last_tun_error = Some(err),
                            },
                            Err(err) => last_tun_error = Some(err),
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(last_tun_error.unwrap_or_else(|| {
                            AppError::new(
                                ErrorCode::RequestTimeout,
                                "Timed out waiting for elevated Mihomo TUN core",
                            )
                        }));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                restore_selections(engine, &baseline)?;
                engine.runtime.verify_tun(&lease.device)
            })();
            (lease, applied)
        };

        #[cfg(unix)]
        let (lease, applied) = {
            let mut lease = crate::platform::TunLease::prepare(
                &self.config.helper_socket,
                settings.ipv6_enabled,
            )?;
            let fd = lease.fd.try_clone().map_err(|_| {
                AppError::new(ErrorCode::PlatformFailed, "Cannot inherit TUN descriptor")
            })?;
            self.engine
                .as_mut()
                .unwrap()
                .supervisor
                .set_tun_fd(Some(fd));
            self.profiles
                .set_tun_device(Some((lease.device.clone(), settings.ipv6_enabled)));
            baseline.network.tun_enabled = true;
            let applied = (|| {
                let candidate = self.profiles.materialize_runtime(
                    &selected,
                    self.config.controller,
                    &self.config.secret,
                )?;
                let engine = self.engine.as_mut().unwrap();
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                core.validate_candidate(&candidate)?;
                core.apply_config(&candidate)?;
                core.health()?;
                restore_selections(engine, &baseline)?;
                // A controller can be healthy even when the TUN listener failed.
                engine.runtime.verify_tun(&lease.device)?;
                lease.activate()
            })();
            (lease, applied)
        };
        if let Err(cause) = applied {
            self.profiles.set_tun_device(None);
            let engine = self.engine.as_mut().unwrap();
            let stopped = engine.supervisor.stop();
            #[cfg(unix)]
            engine.supervisor.set_tun_fd(None);
            #[cfg(windows)]
            engine.supervisor.set_managed_helper_pipe(None);
            let released = lease.release();
            baseline.network.tun_enabled = false;
            let restored = (|| {
                crate::config::restore_runtime_artifact(&path, &previous)?;
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                core.apply_config(&path)?;
                core.health()?;
                restore_selections(engine, &baseline)
            })();
            return Err(AppError::new(
                cause.code,
                format!(
                    "TUN enable failed: {}; recovery {}",
                    cause.message,
                    if stopped.is_ok() && released.is_ok() && restored.is_ok() {
                        "verified"
                    } else {
                        "incomplete; check helper and core"
                    }
                ),
            ));
        }
        self.tun_lease = Some(lease);
        Ok(())
    }

    fn disable_tun(&mut self) -> Result<(), AppError> {
        let baseline = self.tun_baseline().ok();
        // Cleanup is unconditional. A missing profile, dead controller or stop error
        // must never prevent closing both fd copies and the helper connection.
        let stopped = self
            .engine
            .as_mut()
            .map(|engine| {
                let result = engine.supervisor.stop();
                #[cfg(unix)]
                engine.supervisor.set_tun_fd(None);
                #[cfg(windows)]
                engine.supervisor.set_managed_helper_pipe(None);
                result
            })
            .transpose();
        self.profiles.set_tun_device(None);
        let released = self
            .tun_lease
            .take()
            .map(|lease| lease.release())
            .transpose();
        let restarted = (|| {
            if let Some(selected) = self.profiles.selected().cloned() {
                let path = self.profiles.materialize_runtime(
                    &selected,
                    self.config.controller,
                    &self.config.secret,
                )?;
                if let Some(engine) = &mut self.engine {
                    let mut core =
                        SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                    core.apply_config(&path)?;
                    core.health()?;
                    if let Some(mut baseline) = baseline {
                        baseline.network.tun_enabled = false;
                        restore_selections(engine, &baseline)?;
                    }
                }
            }
            Ok::<_, AppError>(())
        })();
        stopped?;
        released?;
        restarted
    }

    pub(super) fn stop_tun_after_failure(&mut self) -> Result<(), AppError> {
        self.optimization.invalidate();
        let result = self.disable_tun();
        self.log_app(
            "error",
            "TUN stopped after its helper lease or core was lost",
        );
        result
    }

    pub(super) fn stop_tun_for_helper_uninstall(&mut self) -> Result<(), AppError> {
        self.optimization.invalidate();
        let result = self.disable_tun();
        self.log_app("info", "TUN stopped before uninstalling privileged helper");
        result
    }
}
