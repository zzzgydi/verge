use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::{
    application::{CoreControl as _, RuntimeControl as _},
    domain::{
        HelperStatus, NetworkSettings, ProxyGroup, ProxySnapshot, RunMode, RuntimeCommandResult,
        TunFailureAlert, TunFailureReason,
    },
};

/// Non-blocking backoff schedule for quiet TUN automatic recovery: 1s, 3s, 5s.
pub(super) const TUN_RECOVERY_BACKOFFS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(5),
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RuntimeBaseline {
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

#[derive(Clone, Debug)]
pub(super) struct TunSessionContext {
    settings: NetworkSettings,
    baseline: Option<RuntimeBaseline>,
    device: String,
}

#[derive(Debug)]
pub(super) enum TunRecoveryPhase {
    Scheduled {
        attempt_index: usize,
        retry_at: Instant,
    },
    InFlight {
        cancel: Arc<AtomicBool>,
    },
}

#[derive(Debug)]
pub(super) struct ActiveTunRecovery {
    generation: u64,
    reason: TunFailureReason,
    initial_detail: String,
    last_error: String,
    context: TunSessionContext,
    phase: TunRecoveryPhase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TunPollAction {
    None,
    RecoveryScheduled,
    LaunchRecoveryAttempt,
}

type AttemptResult = Result<
    (
        crate::platform::TunLease,
        NetworkSettings,
        Option<RuntimeBaseline>,
    ),
    AppError,
>;

pub(super) struct TunRecoveryCompletion {
    pub generation: u64,
    pub attempt_index: usize,
    pub engine: Option<Engine>,
    pub result: AttemptResult,
}

#[derive(Debug)]
pub(super) enum TunRecoveryOutcome {
    None,
    RetryScheduled,
    Recovered(NetworkSettings),
    Exhausted {
        alert: TunFailureAlert,
        network_settings: Option<NetworkSettings>,
    },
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

fn localize_tun_route_conflict_error(lang: crate::i18n::Lang, rollback_verified: bool) -> String {
    let key = if rollback_verified {
        "tun.error.route_conflict"
    } else {
        "tun.error.route_conflict_rollback_incomplete"
    };
    crate::i18n::tr(lang, key).to_owned()
}

fn format_tun_route_conflict_detail(lang: crate::i18n::Lang, interface: Option<&str>) -> String {
    let base = crate::i18n::tr(lang, "tun.error.route_conflict");
    match interface {
        Some(iface) => format!("{base} ({iface})"),
        None => base.to_owned(),
    }
}

fn sanitize_single_line(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(super) fn helper_status_for_config(config: &BackendConfig) -> HelperStatus {
    let client = MacHelperClient::new(&config.helper_socket);
    match client.status() {
        HelperStatus::Ready {
            protocol_version, ..
        } => match client.capabilities() {
            Ok(caps) => {
                #[cfg(windows)]
                let expected_core_sha =
                    SidecarManifest::load(&config.manifest)
                        .ok()
                        .and_then(|manifest| {
                            sidecar_target()
                                .ok()
                                .and_then(|id| manifest.target(id).ok())
                                .map(|entry| entry.executable_sha256.to_ascii_lowercase())
                        });
                #[cfg(windows)]
                let windows_expected =
                    Some((expected_core_sha.as_deref(), config.data_dir.as_path()));
                #[cfg(not(windows))]
                let windows_expected = None;
                crate::platform::evaluate_helper_capabilities(
                    &caps,
                    crate::platform::BUNDLED_HELPER_VERSION,
                    windows_expected,
                    cfg!(windows),
                )
            }
            Err(error) => HelperStatus::Incompatible {
                message: error.message,
                reason: Some(crate::domain::HelperIncompatibilityReason::Unreachable),
                protocol_version: Some(protocol_version),
                helper_version: None,
            },
        },
        status => status,
    }
}

pub(super) fn format_tun_failure_notification(
    language: &str,
    alert: &TunFailureAlert,
) -> (String, String) {
    let lang = crate::i18n::Lang::from_code(language);
    let reason = crate::i18n::tr(lang, alert.reason.label_key());
    let attempts = alert.attempts.to_string();
    let title = sanitize_single_line(&format!(
        "{} — {}",
        crate::identity::AppChannel::current().name(),
        crate::i18n::tr(lang, "tun.alert.title")
    ));
    let body = sanitize_single_line(&crate::i18n::fmt(
        lang,
        if alert.attempts == 0 {
            "tun.alert.startup_notification"
        } else {
            "tun.alert.notification_body"
        },
        &[("reason", reason), ("attempts", &attempts)],
    ));
    (truncate_chars(&title, 63), truncate_chars(&body, 240))
}

pub(super) fn notify_tun_failure(
    notify: impl FnOnce(&str, &str) -> Result<(), AppError>,
    language: &str,
    alert: &TunFailureAlert,
) -> Result<(), AppError> {
    let (title, body) = format_tun_failure_notification(language, alert);
    notify(&title, &body)
}

/// Only explicit TUN or lifecycle operations may interrupt recovery.
/// Configuration writes wait for the worker to hand the engine back.
pub(super) fn cancels_in_flight_recovery(event: &DaemonEvent) -> bool {
    match event {
        DaemonEvent::Tray(TrayCommand::Quit | TrayCommand::RestartApplication) => true,
        DaemonEvent::Ipc(IpcServerEvent::Request { envelope, .. }) => matches!(
            envelope.request,
            UiRequest::Profile(
                AppCommand::QuitApplication
                    | AppCommand::RestartApplication
                    | AppCommand::UninstallHelper
            ) | UiRequest::Runtime(RuntimeCommand::SetNetworkSettings { .. })
        ),
        _ => false,
    }
}

/// While a background TUN recovery worker owns `Backend::engine`, keep realtime ticks,
/// window activation, quit, and read-only queries responsive, and defer mutations
/// until `TunRecoveryAttemptDone` hands `Engine` back.
pub(super) fn deferred_while_in_flight(event: &DaemonEvent) -> bool {
    match event {
        DaemonEvent::TunRecoveryAttemptDone(_)
        | DaemonEvent::ProxyCompleted(_)
        | DaemonEvent::RealtimeTick
        | DaemonEvent::TrayRefreshed(_)
        | DaemonEvent::WorkerDone { .. }
        | DaemonEvent::ProviderUpdateDone { .. }
        | DaemonEvent::McpActivity(_)
        | DaemonEvent::McpAuthPending(_)
        | DaemonEvent::McpClientsUpdated(_)
        | DaemonEvent::Ipc(
            IpcServerEvent::Connected { .. } | IpcServerEvent::Disconnected { .. },
        )
        | DaemonEvent::Tray(TrayCommand::ShowMainWindow | TrayCommand::Quit) => false,
        #[cfg(target_os = "macos")]
        DaemonEvent::HotkeyPressed => false,
        DaemonEvent::Ipc(IpcServerEvent::Request { envelope, .. }) => !matches!(
            envelope.request,
            UiRequest::Profile(
                AppCommand::QuitApplication
                    | AppCommand::DismissTunFailureAlert
                    | AppCommand::DismissStartupConfigQuarantine
                    | AppCommand::GetRecentLogs { .. }
                    | AppCommand::GetApplicationSettings
                    | AppCommand::GetHelperStatus
                    | AppCommand::ListProfiles
                    | AppCommand::GetRuntimeSettings
                    | AppCommand::GetCoreNetworkSettings
                    | AppCommand::GetMcpSnapshot
                    | AppCommand::GetNetworkTestCache
            ) | UiRequest::NetworkTest(crate::domain::NetworkTestCommand::GetState)
                | UiRequest::Optimization(crate::optimization::Command::GetState)
                | UiRequest::Runtime(
                    RuntimeCommand::StartRealtime { .. }
                        | RuntimeCommand::StopRealtime
                        | RuntimeCommand::DrainRealtime
                )
        ),
        _ => true,
    }
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), AppError> {
    if cancel.load(Ordering::SeqCst) {
        Err(AppError::new(ErrorCode::Conflict, "TUN recovery cancelled"))
    } else {
        Ok(())
    }
}

fn validate_tun_helper(
    status: HelperStatus,
    lang: crate::i18n::Lang,
    missing_key: &'static str,
) -> Result<(), AppError> {
    match status {
        HelperStatus::Ready { .. } => Ok(()),
        HelperStatus::NotInstalled => Err(AppError::new(
            ErrorCode::PlatformFailed,
            crate::i18n::tr(lang, missing_key),
        )),
        HelperStatus::Incompatible {
            reason, message, ..
        } => {
            let localized = crate::i18n::fmt_helper_incompatibility_reason(lang, reason, &message);
            Err(AppError::new(
                ErrorCode::PlatformFailed,
                crate::i18n::fmt(
                    lang,
                    "tun.error.helper_incompatible",
                    &[("message", &localized)],
                ),
            ))
        }
    }
}

// Compile and validate all constraints before asking the helper for a device.
fn validate_tun_probe(
    profiles: &mut FileProfileStore,
    engine: &Engine,
    config: &BackendConfig,
    selected: &ProfileId,
    ipv6: bool,
    lang: crate::i18n::Lang,
) -> Result<crate::config::CandidateConfig, AppError> {
    let probe_device = if cfg!(windows) { "Verge" } else { "utun0" };
    profiles.set_tun_device(Some((probe_device.into(), ipv6)));
    let candidate = profiles.yaml(selected).and_then(|yaml| {
        profiles.prepare_runtime_candidate(selected, &yaml, config.controller, &config.secret)
    });
    profiles.set_tun_device(None);
    let candidate = candidate.map_err(|error| localize_tun_config_error(lang, error))?;
    engine.supervisor.validate_candidate(candidate.path())?;
    Ok(candidate)
}

#[cfg(unix)]
fn prepare_tun_lease(
    engine: &mut Engine,
    config: &BackendConfig,
    ipv6: bool,
    cancel: Option<&AtomicBool>,
) -> Result<crate::platform::TunLease, AppError> {
    let lease = crate::platform::TunLease::prepare(&config.helper_socket, ipv6)?;
    if let Some(cancel) = cancel
        && let Err(err) = check_cancelled(cancel)
    {
        let _ = lease.release();
        return Err(err);
    }
    let Ok(fd) = lease.fd.try_clone() else {
        // Recovery explicitly releases the lease. Manual enable drops the unactivated socket.
        if cancel.is_some() {
            let _ = lease.release();
        }
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "Cannot inherit TUN descriptor",
        ));
    };
    engine.supervisor.set_tun_fd(Some(fd));
    Ok(lease)
}

#[cfg(windows)]
fn wait_for_elevated_tun(engine: &mut Engine, cancel: Option<&AtomicBool>) -> Result<(), AppError> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last_tun_error: Option<AppError> = None;
    loop {
        if let Some(cancel) = cancel {
            check_cancelled(cancel)?;
            let _ = engine.supervisor.poll(Instant::now());
        }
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
            // The supervisor checks both proxy port ownership and the managed TUN.
            match engine.supervisor.health(Duration::from_millis(250)) {
                Ok(_) => break,
                Err(err) if err.code == ErrorCode::Conflict => return Err(err),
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
    Ok(())
}

#[cfg(unix)]
fn wait_for_recovered_tun(engine: &mut Engine, cancel: &AtomicBool) -> Result<(), AppError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        check_cancelled(cancel)?;
        let _ = engine.supervisor.poll(Instant::now());
        if !matches!(
            engine.supervisor.state(),
            crate::mihomo::SupervisorState::Running { .. }
        ) {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "TUN-managed Mihomo core exited before becoming healthy",
            ));
        }
        let Err(last_error) = engine.supervisor.health(Duration::from_millis(250)) else {
            break;
        };
        if Instant::now() >= deadline {
            return Err(last_error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[cfg(any(unix, windows))]
fn apply_tun_lease(
    engine: &mut Engine,
    profiles: &FileProfileStore,
    config: &BackendConfig,
    selected: &ProfileId,
    lease: &mut crate::platform::TunLease,
    baseline: Option<&RuntimeBaseline>,
    cancel: Option<&AtomicBool>,
) -> Result<(), AppError> {
    let source = profiles.yaml(selected)?;
    let staged =
        profiles.prepare_runtime_candidate(selected, &source, config.controller, &config.secret)?;
    #[cfg(windows)]
    engine
        .supervisor
        .set_managed_helper_pipe(Some(config.helper_socket.clone()));
    let timeout = Duration::from_secs(if cfg!(windows) { 8 } else { 5 });
    let mut core = SupervisorControl::new(&mut engine.supervisor, timeout);
    core.validate_candidate(staged.path())?;
    let candidate = profiles.commit_runtime_candidate(staged)?;
    core.apply_config(&candidate)?;
    #[cfg(windows)]
    wait_for_elevated_tun(engine, cancel)?;
    #[cfg(unix)]
    if let Some(cancel) = cancel {
        wait_for_recovered_tun(engine, cancel)?;
    } else {
        core.health()?;
    }
    if let Some(cancel) = cancel {
        check_cancelled(cancel)?;
    }
    if let Some(saved) = baseline {
        restore_selections(engine, saved)?;
    }
    // A controller can be healthy even when the TUN listener failed.
    engine.runtime.verify_tun(&lease.device)?;
    #[cfg(unix)]
    {
        lease.activate()?;
        if let Some(cancel) = cancel {
            check_cancelled(cancel)?;
        }
    }
    Ok(())
}

fn cleanup_failed_tun(engine: &mut Engine, lease: crate::platform::TunLease) -> bool {
    let stopped = engine.supervisor.stop();
    #[cfg(unix)]
    engine.supervisor.set_tun_fd(None);
    #[cfg(windows)]
    engine.supervisor.set_managed_helper_pipe(None);
    let released = lease.release();
    stopped.is_ok() && released.is_ok()
}

fn run_tun_recovery_attempt(
    mut engine: Engine,
    mut profiles: FileProfileStore,
    config: BackendConfig,
    selected: ProfileId,
    session: TunSessionContext,
    lang: crate::i18n::Lang,
    cancel: Arc<AtomicBool>,
) -> (Engine, AttemptResult) {
    let TunSessionContext {
        settings,
        mut baseline,
        ..
    } = session;
    let result = (|| {
        check_cancelled(&cancel)?;
        validate_tun_helper(
            helper_status_for_config(&config),
            lang,
            "tun.alert.helper_unavailable",
        )?;
        check_cancelled(&cancel)?;
        let _probe = validate_tun_probe(
            &mut profiles,
            &engine,
            &config,
            &selected,
            settings.ipv6_enabled,
            lang,
        )?;
        check_cancelled(&cancel)?;

        #[cfg(windows)]
        let mut lease = crate::platform::TunLease::managed_marker("Verge");
        #[cfg(unix)]
        let mut lease =
            prepare_tun_lease(&mut engine, &config, settings.ipv6_enabled, Some(&cancel))?;
        #[cfg(any(unix, windows))]
        let applied = (|| {
            profiles.set_tun_device(Some((lease.device.clone(), settings.ipv6_enabled)));
            if let Some(saved) = &mut baseline {
                saved.network.tun_enabled = true;
            }
            apply_tun_lease(
                &mut engine,
                &profiles,
                &config,
                &selected,
                &mut lease,
                baseline.as_ref(),
                Some(&cancel),
            )?;
            let actual = engine.runtime.network_settings()?;
            if !actual.tun_enabled {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "TUN state verification failed after recovery",
                ));
            }
            let updated_baseline = engine.runtime.mode().ok().and_then(|mode| {
                engine
                    .runtime
                    .proxy_groups()
                    .ok()
                    .map(|groups| RuntimeBaseline::new(mode, actual.clone(), groups))
            });
            Ok((actual, updated_baseline))
        })();

        #[cfg(all(not(unix), not(windows)))]
        let (lease, applied): (
            crate::platform::TunLease,
            Result<(NetworkSettings, Option<RuntimeBaseline>), AppError>,
        ) = (
            crate::platform::TunLease {
                device: String::new(),
            },
            Err(AppError::new(
                ErrorCode::PlatformFailed,
                "TUN recovery is unsupported on this platform",
            )),
        );

        match applied {
            Ok((actual, updated_baseline)) => Ok((lease, actual, updated_baseline)),
            Err(cause) => {
                cleanup_failed_tun(&mut engine, lease);
                Err(cause)
            }
        }
    })();

    (engine, result)
}

impl Backend {
    pub(super) fn tun_recovery_active(&self) -> bool {
        self.tun_recovery.is_some()
    }

    pub(super) fn ensure_tun_recovery_idle(&self) -> Result<(), AppError> {
        if self.tun_recovery_active() {
            let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
            return Err(AppError::new(
                ErrorCode::Conflict,
                crate::i18n::tr(lang, "tun.error.recovering"),
            ));
        }
        Ok(())
    }

    pub(super) fn tun_recovery_in_flight(&self) -> bool {
        matches!(
            self.tun_recovery.as_ref().map(|r| &r.phase),
            Some(TunRecoveryPhase::InFlight { .. })
        )
    }

    pub(super) fn interrupt_tun_attempt(&self) {
        if let Some(TunRecoveryPhase::InFlight { cancel }) =
            self.tun_recovery.as_ref().map(|r| &r.phase)
        {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    fn interrupted_recovery_path(&self) -> PathBuf {
        self.config
            .paths()
            .runtime_dir()
            .join("tun-recovery-interrupted")
    }

    pub(super) fn cancel_tun_recovery_on_exit(&mut self) {
        self.record_tun_on_clean_exit();
        self.record_tun_interruption_on_exit();
        self.cancel_tun_recovery();
    }

    pub(super) fn record_tun_interruption_on_exit(&mut self) {
        // Carry only a warning across restarts, never authority to enable TUN.
        if (self.tun_recovery_active()
            || self
                .tun_failure_alert
                .as_ref()
                .is_some_and(|alert| alert.reason == TunFailureReason::RecoveryInterrupted))
            && let Err(err) = crate::config::atomic_write_private(
                &self.interrupted_recovery_path(),
                b"interrupted\n",
            )
        {
            self.log_app("error", format!("无法保存 TUN 恢复中断提示: {err}"));
        }
    }

    pub(super) fn restore_tun_interruption_notice(&mut self) {
        match fs::remove_file(self.interrupted_recovery_path()) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                self.log_app("error", format!("无法清除 TUN 恢复中断提示: {err}"));
                return;
            }
        }
        if self.tun_lease.is_some() || self.tun_failure_alert.is_some() {
            return;
        }
        self.tun_alert_seq += 1;
        self.tun_failure_alert = Some(TunFailureAlert {
            id: self.tun_alert_seq,
            reason: TunFailureReason::RecoveryInterrupted,
            attempts: 0,
            backoff_seconds: Vec::new(),
            initial_detail: String::new(),
            last_error: String::new(),
            occurred_at: unix_timestamp().unwrap_or_default(),
            diagnostics: "TUN recovery interrupted by shutdown. TUN is off.".into(),
        });
    }

    /// Cancels any scheduled or in-flight automatic TUN recovery so explicit
    /// user disable, helper uninstall, or app shutdown never
    /// restarts TUN behind the user's back.
    pub(super) fn cancel_tun_recovery(&mut self) {
        if let Some(active) = self.tun_recovery.take() {
            if let TunRecoveryPhase::InFlight { cancel } = active.phase {
                cancel.store(true, Ordering::SeqCst);
            }
            self.tun_recovery_generation = self.tun_recovery_generation.wrapping_add(1);
            self.log_app("info", "已取消待执行的 TUN 自动恢复");
        }
        self.tun_session = None;
    }

    pub(super) fn dismiss_tun_failure_alert(&mut self) -> bool {
        self.tun_failure_alert.take().is_some()
    }

    pub(super) fn record_tun_runtime_selection(&mut self, request: &RuntimeCommand) {
        let Some(session) = self.tun_session.as_mut() else {
            return;
        };
        let Some(baseline) = session.baseline.as_mut() else {
            return;
        };
        match request {
            RuntimeCommand::SetMode { mode } => {
                baseline.mode = *mode;
            }
            RuntimeCommand::SelectProxy { group, proxy } => {
                if let Some(entry) = baseline.groups.iter_mut().find(|g| g.name == *group) {
                    entry.selected = Some(proxy.clone());
                }
            }
            _ => {}
        }
    }

    pub(super) fn poll_tun_at(&mut self, now: Instant) -> Result<TunPollAction, AppError> {
        if self.quit_requested || self.restart_requested {
            return Ok(TunPollAction::None);
        }

        if let Some(active) = &self.tun_recovery {
            return match &active.phase {
                TunRecoveryPhase::Scheduled { retry_at, .. } if now >= *retry_at => {
                    Ok(TunPollAction::LaunchRecoveryAttempt)
                }
                _ => Ok(TunPollAction::None),
            };
        }

        if self.tun_lease.is_none() {
            if let Some(engine) = &mut self.engine {
                let previous = engine.supervisor.state().clone();
                engine.supervisor.poll(now)?;
                if *engine.supervisor.state() != previous {
                    self.optimization.invalidate();
                }
            }
            return Ok(TunPollAction::None);
        }

        // TUN is supposed to be active: detect helper disconnect, managed core exit,
        // or runtime TUN state verification failure and begin quiet auto-recovery.
        let mut detected = self
            .tun_lease
            .as_ref()
            .is_some_and(|lease| !lease.connected())
            .then(|| {
                (
                    TunFailureReason::HelperDisconnected,
                    "Privileged helper lease disconnected".to_owned(),
                )
            });

        if detected.is_none()
            && let Some(engine) = &mut self.engine
        {
            let previous = engine.supervisor.state().clone();
            match engine.supervisor.poll(now) {
                Ok(()) => {
                    if *engine.supervisor.state() != previous {
                        self.optimization.invalidate();
                    }
                }
                Err(error) => {
                    detected = Some((self.classify_core_or_helper_failure(), error.message));
                }
            }
        }

        if detected.is_none()
            && self.engine.as_ref().is_none_or(|e| {
                !matches!(
                    e.supervisor.state(),
                    crate::mihomo::SupervisorState::Running { .. }
                )
            })
        {
            let helper = self.helper_status();
            let reason = match helper {
                HelperStatus::Ready { .. } => TunFailureReason::ManagedCoreExited,
                HelperStatus::NotInstalled | HelperStatus::Incompatible { .. } => {
                    TunFailureReason::HelperDisconnected
                }
            };
            let detail = self.describe_managed_core_exit(&helper);
            detected = Some((reason, detail));
        }

        if detected.is_none()
            && let Some(lease) = &self.tun_lease
        {
            let device = lease.device.clone();
            match self.engine.as_mut() {
                Some(engine) => {
                    if let Err(error) = engine.runtime.verify_tun(&device) {
                        detected = Some((TunFailureReason::StateVerificationFailed, error.message));
                    }
                }
                None => {
                    detected = Some((
                        TunFailureReason::ManagedCoreExited,
                        "Mihomo engine is not running".into(),
                    ));
                }
            }
        }

        if let Some((reason, detail)) = detected {
            self.begin_tun_recovery(reason, detail, now);
            return Ok(TunPollAction::RecoveryScheduled);
        }

        Ok(TunPollAction::None)
    }

    fn classify_core_or_helper_failure(&self) -> TunFailureReason {
        match self.helper_status() {
            HelperStatus::Ready { .. } => TunFailureReason::ManagedCoreExited,
            HelperStatus::NotInstalled | HelperStatus::Incompatible { .. } => {
                TunFailureReason::HelperDisconnected
            }
        }
    }

    fn describe_managed_core_exit(&mut self, helper: &HelperStatus) -> String {
        let mut exit_code: Option<i32> = None;
        let last_stderr = if let Some(engine) = &mut self.engine {
            for event in engine.supervisor.drain_events() {
                match event {
                    crate::mihomo::SupervisorEvent::Exited { code } => exit_code = code,
                    crate::mihomo::SupervisorEvent::Failed { last_code, .. } => {
                        exit_code = last_code
                    }
                    _ => {}
                }
            }
            if exit_code.is_none()
                && let crate::mihomo::SupervisorState::Failed { last_code, .. } =
                    engine.supervisor.state()
            {
                exit_code = *last_code;
            }
            engine
                .supervisor
                .logs()
                .into_iter()
                .rev()
                .find(|line| {
                    !line.message.trim().is_empty() && !line.message.contains("level=info")
                })
                .map(|line| line.message)
        } else {
            None
        };
        let helper_note = match helper {
            HelperStatus::Ready { .. } => None,
            HelperStatus::NotInstalled => Some("Privileged helper service is unavailable".into()),
            HelperStatus::Incompatible { message, .. } => {
                Some(format!("Privileged helper incompatible: {message}"))
            }
        };
        if let Some(note) = helper_note {
            return note;
        }
        match (exit_code, last_stderr) {
            (Some(code), Some(stderr)) => {
                format!("TUN-managed Mihomo core exited with code {code}: {stderr}")
            }
            (Some(code), None) => format!("TUN-managed Mihomo core exited with code {code}"),
            (None, Some(stderr)) => {
                format!("TUN-managed Mihomo core exited unexpectedly: {stderr}")
            }
            (None, None) => "TUN-managed Mihomo core exited unexpectedly".into(),
        }
    }

    fn capture_tun_context(&mut self) -> TunSessionContext {
        let latest_baseline = self.tun_baseline().ok();
        let device = self
            .tun_lease
            .as_ref()
            .map(|lease| lease.device.clone())
            .or_else(|| self.tun_session.as_ref().map(|ctx| ctx.device.clone()))
            .unwrap_or_else(|| if cfg!(windows) { "Verge" } else { "utun0" }.into());
        let mut context = self.tun_session.clone().unwrap_or_else(|| {
            let ipv6_enabled = self.profiles.network_override_ref().is_some_and(|n| n.ipv6);
            TunSessionContext {
                settings: NetworkSettings {
                    tun_enabled: true,
                    dns_enabled: true,
                    ipv6_enabled,
                },
                baseline: None,
                device: device.clone(),
            }
        });
        context.device = device;
        if let Some(baseline) = latest_baseline {
            context.settings.dns_enabled = baseline.network.dns_enabled;
            context.settings.ipv6_enabled = baseline.network.ipv6_enabled;
            context.baseline = Some(baseline);
        }

        context
    }

    fn begin_tun_recovery(&mut self, reason: TunFailureReason, raw_detail: String, now: Instant) {
        let context = self.capture_tun_context();
        // Tear down the broken lease and stop the broken TUN core immediately so
        // CoreSupervisor's own backoff does not race our 1/3/5s recovery schedule
        // and no stale descriptor or route lease remains open.
        self.optimization.invalidate();
        if let Some(engine) = &mut self.engine {
            let _ = engine.supervisor.stop();
            #[cfg(unix)]
            engine.supervisor.set_tun_fd(None);
            #[cfg(windows)]
            engine.supervisor.set_managed_helper_pipe(None);
        }
        self.profiles.set_tun_device(None);
        if let Some(lease) = self.tun_lease.take() {
            let _ = lease.release();
        }

        self.tun_recovery_generation = self.tun_recovery_generation.wrapping_add(1);
        let generation = self.tun_recovery_generation;
        let initial_detail = sanitize_single_line(&self.redact_tun_text(&raw_detail));
        let delay = TUN_RECOVERY_BACKOFFS[0];
        self.tun_recovery = Some(ActiveTunRecovery {
            generation,
            reason,
            initial_detail: initial_detail.clone(),
            last_error: initial_detail.clone(),
            context,
            phase: TunRecoveryPhase::Scheduled {
                attempt_index: 0,
                retry_at: now + delay,
            },
        });
        self.log_app(
            "warning",
            format!(
                "TUN 异常（{}）：{}；将在 {}s 后静默尝试自动恢复 (1/{})",
                reason.as_str(),
                initial_detail,
                delay.as_secs(),
                TUN_RECOVERY_BACKOFFS.len()
            ),
        );
    }

    pub(super) fn spawn_tun_recovery_attempt(&mut self, events: &Sender<DaemonEvent>) {
        if self.quit_requested || self.restart_requested {
            self.cancel_tun_recovery();
            return;
        }
        let Some(active) = self.tun_recovery.as_mut() else {
            return;
        };
        let TunRecoveryPhase::Scheduled { attempt_index, .. } = active.phase else {
            return;
        };
        let generation = active.generation;
        let session = active.context.clone();

        let Some(selected) = self.profiles.selected().cloned() else {
            let _ = events.send(DaemonEvent::TunRecoveryAttemptDone(Box::new(
                TunRecoveryCompletion {
                    generation,
                    attempt_index,
                    engine: self.engine.take(),
                    result: Err(AppError::new(
                        ErrorCode::NotFound,
                        "No active profile selected for TUN recovery",
                    )),
                },
            )));
            return;
        };
        let Some(engine) = self.engine.take() else {
            let _ = events.send(DaemonEvent::TunRecoveryAttemptDone(Box::new(
                TunRecoveryCompletion {
                    generation,
                    attempt_index,
                    engine: None,
                    result: Err(AppError::new(
                        ErrorCode::CoreUnavailable,
                        "Core is not available for TUN recovery",
                    )),
                },
            )));
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        active.phase = TunRecoveryPhase::InFlight {
            cancel: Arc::clone(&cancel),
        };
        let profiles = self.profiles.clone();
        let config = self.config.clone();
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        let done = events.clone();
        let retry_profile = selected.clone();

        self.log_app(
            "info",
            format!(
                "正在静默自动恢复 TUN（第 {}/{} 次）",
                attempt_index + 1,
                TUN_RECOVERY_BACKOFFS.len()
            ),
        );

        let spawned = std::thread::Builder::new()
            .name("verge-tun-recovery".into())
            .spawn(move || {
                let (engine, result) = run_tun_recovery_attempt(
                    engine, profiles, config, selected, session, lang, cancel,
                );
                let _ = done.send(DaemonEvent::TunRecoveryAttemptDone(Box::new(
                    TunRecoveryCompletion {
                        generation,
                        attempt_index,
                        engine: Some(engine),
                        result,
                    },
                )));
            });
        if let Err(error) = spawned {
            // A failed spawn drops the moved, stopped engine. Rebuild it
            // before completing this attempt so the daemon can still fallback.
            let engine = self.build_engine(&retry_profile, None);
            let message = match &engine {
                Ok(_) => format!("Cannot start TUN recovery worker: {error}"),
                Err(cause) => format!(
                    "Cannot start TUN recovery worker: {error}. {}",
                    cause.message
                ),
            };
            let _ = events.send(DaemonEvent::TunRecoveryAttemptDone(Box::new(
                TunRecoveryCompletion {
                    generation,
                    attempt_index,
                    engine: engine.ok(),
                    result: Err(AppError::new(ErrorCode::PlatformFailed, message)),
                },
            )));
        }
    }

    pub(super) fn finish_tun_recovery_attempt(
        &mut self,
        completion: TunRecoveryCompletion,
        now: Instant,
    ) -> TunRecoveryOutcome {
        if let Some(engine) = completion.engine {
            self.engine = Some(engine);
        }

        let interrupted = self.tun_recovery.as_mut().is_some_and(|active| {
            if active.generation == completion.generation
                && let TunRecoveryPhase::InFlight { cancel } = &active.phase
                && cancel.load(Ordering::SeqCst)
            {
                // The queued stop runs before the next poll. If its client has
                // disconnected or the request is rejected, retry the same attempt.
                active.phase = TunRecoveryPhase::Scheduled {
                    attempt_index: completion.attempt_index,
                    retry_at: now + TUN_RECOVERY_BACKOFFS[completion.attempt_index],
                };
                return true;
            }
            false
        });
        let stale = interrupted
            || self.quit_requested
            || self.restart_requested
            || self
                .tun_recovery
                .as_ref()
                .is_none_or(|active| active.generation != completion.generation);

        if stale {
            if let Ok((lease, _, _)) = completion.result {
                if let Some(engine) = &mut self.engine {
                    let _ = engine.supervisor.stop();
                    #[cfg(unix)]
                    engine.supervisor.set_tun_fd(None);
                    #[cfg(windows)]
                    engine.supervisor.set_managed_helper_pipe(None);
                }
                self.profiles.set_tun_device(None);
                let _ = lease.release();
            }
            return TunRecoveryOutcome::None;
        }

        match completion.result {
            Ok((lease, actual_settings, updated_baseline)) => {
                let active = self
                    .tun_recovery
                    .take()
                    .expect("checked active recovery above");
                let mut context = active.context;
                context.device.clone_from(&lease.device);
                context.settings = actual_settings.clone();
                if let Some(baseline) = updated_baseline {
                    context.baseline = Some(baseline);
                }
                self.profiles
                    .set_tun_device(Some((lease.device.clone(), actual_settings.ipv6_enabled)));
                self.tun_lease = Some(lease);
                self.tun_session = Some(context);
                self.tun_failure_alert = None;
                self.optimization.invalidate();
                self.log_app(
                    "info",
                    format!(
                        "TUN 静默自动恢复成功（第 {}/{} 次尝试）",
                        completion.attempt_index + 1,
                        TUN_RECOVERY_BACKOFFS.len()
                    ),
                );
                TunRecoveryOutcome::Recovered(actual_settings)
            }
            Err(error) => {
                let redacted_error = sanitize_single_line(&self.redact_tun_text(&error.message));
                self.log_app(
                    "warning",
                    format!(
                        "TUN 静默自动恢复第 {}/{} 次失败: {}",
                        completion.attempt_index + 1,
                        TUN_RECOVERY_BACKOFFS.len(),
                        redacted_error
                    ),
                );
                if let Some(iface) = crate::platform::TunLease::parse_route_conflict_error(&error) {
                    let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
                    let mut active = self
                        .tun_recovery
                        .take()
                        .expect("checked active recovery above");
                    active.reason = TunFailureReason::RouteConflict;
                    active.last_error =
                        sanitize_single_line(&format_tun_route_conflict_detail(lang, iface));
                    self.tun_session = None;
                    let completed_count =
                        (completion.attempt_index + 1).min(TUN_RECOVERY_BACKOFFS.len());
                    return self.finalize_tun_recovery_failure(
                        active,
                        &TUN_RECOVERY_BACKOFFS[..completed_count],
                    );
                }
                let next_index = completion.attempt_index + 1;
                if next_index < TUN_RECOVERY_BACKOFFS.len() {
                    let delay = TUN_RECOVERY_BACKOFFS[next_index];
                    if let Some(active) = self.tun_recovery.as_mut() {
                        active.last_error = redacted_error;
                        active.phase = TunRecoveryPhase::Scheduled {
                            attempt_index: next_index,
                            retry_at: now + delay,
                        };
                    }
                    self.log_app(
                        "info",
                        format!(
                            "将在 {}s 后进行第 {}/{} 次 TUN 自动恢复",
                            delay.as_secs(),
                            next_index + 1,
                            TUN_RECOVERY_BACKOFFS.len()
                        ),
                    );
                    TunRecoveryOutcome::RetryScheduled
                } else {
                    let mut active = self
                        .tun_recovery
                        .take()
                        .expect("checked active recovery above");
                    active.last_error = redacted_error;
                    self.tun_session = None;
                    self.finalize_tun_recovery_failure(active, &TUN_RECOVERY_BACKOFFS)
                }
            }
        }
    }

    fn finalize_tun_recovery_failure(
        &mut self,
        active: ActiveTunRecovery,
        backoffs: &[Duration],
    ) -> TunRecoveryOutcome {
        self.optimization.invalidate();
        self.profiles.set_tun_device(None);
        if let Some(engine) = &mut self.engine {
            let _ = engine.supervisor.stop();
            #[cfg(unix)]
            engine.supervisor.set_tun_fd(None);
            #[cfg(windows)]
            engine.supervisor.set_managed_helper_pipe(None);
        }

        // Fall back to standard non-TUN core (no Kill Switch; traffic may go direct).
        let fallback_error = self
            .restore_non_tun_core(active.context.baseline.clone())
            .err();
        let redacted_fallback_error = fallback_error
            .as_ref()
            .map(|err| sanitize_single_line(&self.redact_tun_text(&err.message)));

        let network_settings = self
            .engine
            .as_mut()
            .and_then(|engine| engine.runtime.network_settings().ok())
            .or(Some(NetworkSettings {
                tun_enabled: false,
                dns_enabled: active.context.settings.dns_enabled,
                ipv6_enabled: active.context.settings.ipv6_enabled,
            }));

        let alert = self.build_tun_failure_alert(
            active.reason,
            &active.initial_detail,
            &active.last_error,
            backoffs,
            redacted_fallback_error.as_deref(),
        );
        self.tun_failure_alert = Some(alert.clone());
        self.log_app(
            "error",
            format!(
                "TUN 自动恢复在 {} 次重试后失败（{}），流量可能直连: {}",
                alert.attempts,
                alert.reason.as_str(),
                alert.last_error
            ),
        );
        TunRecoveryOutcome::Exhausted {
            alert,
            network_settings,
        }
    }

    fn restore_non_tun_core(&mut self, baseline: Option<RuntimeBaseline>) -> Result<(), AppError> {
        let Some(selected) = self.profiles.selected().cloned() else {
            return Ok(());
        };
        let path = self.profiles.materialize_runtime(
            &selected,
            self.config.controller,
            &self.config.secret,
        )?;
        if let Some(engine) = &mut self.engine {
            let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
            core.apply_config(&path)?;
            core.health()?;
            if let Some(mut baseline) = baseline {
                baseline.network.tun_enabled = false;
                restore_selections(engine, &baseline)?;
            }
        }
        Ok(())
    }

    pub(super) fn redact_tun_text(&self, text: &str) -> String {
        let mut redacted = self.redact_text(text);
        let data_dir = self.config.data_dir.display().to_string();
        if !data_dir.is_empty() && redacted.contains(&data_dir) {
            redacted = redacted.replace(&data_dir, "[REDACTED_DATA_DIR]");
        }
        let helper_socket = self.config.helper_socket.display().to_string();
        if !helper_socket.is_empty() && redacted.contains(&helper_socket) {
            redacted = redacted.replace(&helper_socket, "[REDACTED_HELPER_ENDPOINT]");
        }
        redacted
    }

    fn build_tun_failure_alert(
        &mut self,
        reason: TunFailureReason,
        initial_detail: &str,
        last_error: &str,
        backoffs: &[Duration],
        fallback_error: Option<&str>,
    ) -> TunFailureAlert {
        self.tun_alert_seq = self.tun_alert_seq.wrapping_add(1);
        let occurred_at = unix_timestamp().unwrap_or(0);
        let attempts = backoffs.len() as u32;
        let backoff_seconds: Vec<u64> = backoffs.iter().map(Duration::as_secs).collect();
        let helper_summary = match self.helper_status() {
            HelperStatus::Ready {
                protocol_version,
                helper_version,
                upgrade_available,
                ..
            } => match (helper_version.as_deref(), upgrade_available) {
                (Some(version), true) => {
                    format!("ready(v{version}, proto=v{protocol_version}, upgrade_available)")
                }
                (Some(version), false) => {
                    format!("ready(v{version}, proto=v{protocol_version})")
                }
                (None, true) => {
                    format!("ready(proto=v{protocol_version}, upgrade_available)")
                }
                (None, false) => format!("ready(v{protocol_version})"),
            },
            HelperStatus::NotInstalled => "unavailable".into(),
            HelperStatus::Incompatible {
                reason, message, ..
            } => {
                let detail = sanitize_single_line(&self.redact_tun_text(&message));
                match reason {
                    Some(reason) => format!("incompatible({}: {detail})", reason.as_str()),
                    None => format!("incompatible({detail})"),
                }
            }
        };
        let system_proxy_enabled = self.system_proxy.state().is_ok_and(|s| s.unified_enabled());
        let fallback_status = match fallback_error {
            None => "restored_non_tun".to_owned(),
            Some(err) => format!("failed({err})"),
        };
        // Unrelated log entries may contain browsing history or private profile names.
        let suggestion_en = crate::i18n::tr(crate::i18n::Lang::En, reason.suggestion_key());
        let suggestion_zh = crate::i18n::tr(crate::i18n::Lang::ZhCn, reason.suggestion_key());
        let backoff_list = backoff_seconds
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ");

        let diagnostics = format!(
            concat!(
                "Verge TUN Recovery Failure Diagnostics (Redacted)\n",
                "app_version: {app_version}\n",
                "platform: {os} ({arch})\n",
                "occurred_at_unix: {occurred_at}\n",
                "reason: {reason}\n",
                "recovery_attempts: {attempts} (backoff_seconds: {backoff_list})\n",
                "helper_status: {helper_summary}\n",
                "system_proxy_enabled: {system_proxy_enabled}\n",
                "fallback_core_status: {fallback_status}\n",
                "traffic_notice: TUN recovery failed; system traffic may go direct (no Kill Switch).\n",
                "initial_failure: {initial_detail}\n",
                "last_recovery_error: {last_error}\n",
                "suggested_action_en: {suggestion_en}\n",
                "suggested_action_zh: {suggestion_zh}\n"
            ),
            app_version = env!("CARGO_PKG_VERSION"),
            os = std::env::consts::OS,
            arch = std::env::consts::ARCH,
            occurred_at = occurred_at,
            reason = reason.as_str(),
            attempts = attempts,
            backoff_list = backoff_list,
            helper_summary = helper_summary,
            system_proxy_enabled = system_proxy_enabled,
            fallback_status = fallback_status,
            initial_detail = initial_detail,
            last_error = last_error,
            suggestion_en = suggestion_en,
            suggestion_zh = suggestion_zh,
        );
        TunFailureAlert {
            id: self.tun_alert_seq,
            reason,
            initial_detail: initial_detail.to_owned(),
            last_error: last_error.to_owned(),
            attempts,
            backoff_seconds,
            occurred_at,
            diagnostics,
        }
    }

    pub(super) fn notify_tun_recovery_failed(&self, alert: &TunFailureAlert) {
        let language = self.settings.get().language.clone();
        let alert = alert.clone();
        std::thread::spawn(move || {
            if let Err(error) = notify_tun_failure(
                |title, body| crate::platform::MacNotifier::new(ProcessRunner).notify(title, body),
                &language,
                &alert,
            ) {
                eprintln!(
                    "[verge] TUN recovery failure notification: {}",
                    error.message
                );
            }
        });
    }

    pub(super) fn tun_toggle_settings(
        &mut self,
        enabled: bool,
    ) -> Result<NetworkSettings, AppError> {
        // The existing disable path must also work with an unreachable controller.
        let mut settings = if !enabled && self.tun_lease.is_some() {
            self.tun_session
                .as_ref()
                .map(|s| s.settings.clone())
                .unwrap_or_default()
        } else {
            let Some(engine) = &mut self.engine else {
                return Err(self.runtime_unavailable());
            };
            engine.runtime.network_settings()?
        };
        settings.tun_enabled = enabled;
        Ok(settings)
    }

    pub(super) fn set_tun_network(
        &mut self,
        settings: &NetworkSettings,
    ) -> Result<RuntimeCommandResult, AppError> {
        if self.config.channel.is_dev() && settings.tun_enabled {
            return Err(crate::identity::dev_restriction());
        }
        // Turning off must remain possible when the controller is already dead or
        // while quiet auto-recovery is waiting between backoff attempts.
        if !settings.tun_enabled && (self.tun_lease.is_some() || self.tun_recovery.is_some()) {
            let saved_baseline = self
                .tun_recovery
                .as_ref()
                .and_then(|active| active.context.baseline.clone());
            self.cancel_tun_recovery();
            self.tun_failure_alert = None;
            if let Some(baseline) = saved_baseline {
                self.tun_session = Some(TunSessionContext {
                    settings: settings.clone(),
                    baseline: Some(baseline),
                    device: String::new(),
                });
            }
            self.disable_tun()?;
        } else {
            let saved_recovery_baseline = if settings.tun_enabled && self.tun_recovery.is_some() {
                let baseline = self
                    .tun_recovery
                    .as_ref()
                    .and_then(|active| active.context.baseline.clone());
                self.cancel_tun_recovery();
                baseline
            } else {
                None
            };
            if settings.tun_enabled && self.tun_lease.is_none() {
                self.enable_tun_with_baseline(settings, saved_recovery_baseline)?;
                self.tun_failure_alert = None;
            } else {
                let engine = self.engine.as_mut().ok_or_else(|| {
                    AppError::new(ErrorCode::CoreUnavailable, "Core is not running")
                })?;
                let current = engine.runtime.network_settings()?;
                if settings != &current {
                    if self.tun_lease.is_some() {
                        return Err(AppError::new(
                            ErrorCode::Conflict,
                            "Disable TUN before changing DNS or IPv6",
                        ));
                    }
                    engine.runtime.set_network_settings(settings)?;
                }
                if !settings.tun_enabled {
                    self.tun_failure_alert = None;
                }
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
        if actual.tun_enabled
            && let Some(session) = self.tun_session.as_mut()
        {
            session.settings = actual.clone();
        }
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

    fn enable_tun_with_baseline(
        &mut self,
        settings: &NetworkSettings,
        saved_baseline: Option<RuntimeBaseline>,
    ) -> Result<(), AppError> {
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        validate_tun_helper(self.helper_status(), lang, "tun.error.helper_not_installed")?;
        let selected = self
            .profiles
            .selected()
            .cloned()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Select a profile first"))?;
        if self.engine.is_none() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "Core is not running",
            ));
        }
        let mut baseline = match saved_baseline {
            Some(baseline) => baseline,
            None => self.tun_baseline()?,
        };
        if settings.ipv6_enabled != baseline.network.ipv6_enabled
            || settings.dns_enabled != baseline.network.dns_enabled
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Save DNS and IPv6 settings before enabling TUN",
            ));
        }
        let path = self.config.paths().runtime_config_yaml();
        let previous = self.profiles.runtime_bytes()?;
        let _probe = validate_tun_probe(
            &mut self.profiles,
            self.engine.as_ref().unwrap(),
            &self.config,
            &selected,
            settings.ipv6_enabled,
            lang,
        )?;
        #[cfg(windows)]
        let mut lease = crate::platform::TunLease::managed_marker("Verge");
        #[cfg(unix)]
        let mut lease = prepare_tun_lease(
            self.engine.as_mut().unwrap(),
            &self.config,
            settings.ipv6_enabled,
            None,
        )
        .map_err(|cause| {
            if crate::platform::TunLease::parse_route_conflict_error(&cause).is_some() {
                self.format_manual_tun_enable_error(lang, cause, true)
            } else {
                cause
            }
        })?;
        self.profiles
            .set_tun_device(Some((lease.device.clone(), settings.ipv6_enabled)));
        baseline.network.tun_enabled = true;
        let engine = self.engine.as_mut().unwrap();
        if let Err(cause) = apply_tun_lease(
            engine,
            &self.profiles,
            &self.config,
            &selected,
            &mut lease,
            Some(&baseline),
            None,
        ) {
            self.profiles.set_tun_device(None);
            let cleaned = cleanup_failed_tun(engine, lease);
            baseline.network.tun_enabled = false;
            let restored = (|| {
                crate::config::restore_runtime_artifact(&path, &previous)?;
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                core.apply_config(&path)?;
                core.health()?;
                restore_selections(engine, &baseline)
            })();
            let rollback_verified = cleaned && restored.is_ok();
            return Err(self.format_manual_tun_enable_error(lang, cause, rollback_verified));
        }
        let device = lease.device.clone();
        self.tun_lease = Some(lease);
        self.tun_session = Some(TunSessionContext {
            settings: NetworkSettings {
                tun_enabled: true,
                dns_enabled: settings.dns_enabled,
                ipv6_enabled: settings.ipv6_enabled,
            },
            baseline: Some(baseline),
            device,
        });
        Ok(())
    }

    fn format_manual_tun_enable_error(
        &mut self,
        lang: crate::i18n::Lang,
        cause: AppError,
        rollback_verified: bool,
    ) -> AppError {
        if let Some(iface) = crate::platform::TunLease::parse_route_conflict_error(&cause) {
            let sanitized = sanitize_single_line(&self.redact_tun_text(&cause.message));
            match iface {
                Some(iface) => self.log_app(
                    "warning",
                    format!("开启 TUN 时检测到冲突路由 ({iface}): {sanitized}"),
                ),
                None => self.log_app("warning", format!("开启 TUN 时检测到冲突路由: {sanitized}")),
            }
            return AppError::new(
                ErrorCode::Conflict,
                localize_tun_route_conflict_error(lang, rollback_verified),
            );
        }
        AppError::new(
            cause.code,
            format!(
                "TUN enable failed: {}; recovery {}",
                cause.message,
                if rollback_verified {
                    "verified"
                } else {
                    "incomplete; check helper and core"
                }
            ),
        )
    }

    fn disable_tun(&mut self) -> Result<(), AppError> {
        let saved_baseline = self
            .tun_session
            .as_ref()
            .and_then(|session| session.baseline.clone());
        let baseline = self.tun_baseline().ok().or(saved_baseline);
        let stopped = self.close_tun_lease();
        let restarted = self.restore_non_tun_core(baseline);
        stopped.and(restarted)
    }

    fn close_tun_lease(&mut self) -> Result<(), AppError> {
        self.tun_session = None;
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
        stopped?;
        released?;
        Ok(())
    }

    #[cfg(all(test, unix))]
    pub(super) fn stop_tun_after_failure(&mut self) -> Result<(), AppError> {
        self.cancel_tun_recovery();
        self.optimization.invalidate();
        let result = self.disable_tun();
        self.log_app(
            "error",
            "TUN stopped after its helper lease or core was lost",
        );
        result
    }

    pub(super) fn tun_context_for_helper_change(&mut self) -> Option<TunSessionContext> {
        if let Some(active) = &self.tun_recovery {
            return Some(active.context.clone());
        }
        self.tun_lease.is_some().then(|| self.capture_tun_context())
    }

    pub(super) fn finish_helper_upgrade(
        &mut self,
        session: Option<TunSessionContext>,
        result: Result<HelperStatus, AppError>,
    ) -> Result<HelperStatus, AppError> {
        let Some(session) = session else {
            return result;
        };
        // A refusal or preflight failure need not have disturbed the old service.
        if let Err(error) = &result
            && (error.code == ErrorCode::PermissionDenied
                || self.tun_recovery_active()
                || self
                    .tun_lease
                    .as_ref()
                    .is_some_and(|lease| lease.connected())
                    && self
                        .engine
                        .as_mut()
                        .is_some_and(|engine| engine.runtime.verify_tun(&session.device).is_ok()))
        {
            return result;
        }
        // The installer verified a replacement service. It cannot acknowledge
        // a release on the previous service's closed socket or named pipe.
        // Never ignore a stop failure or skip the non-TUN health check.
        if result.is_ok() {
            #[cfg(unix)]
            self.tun_lease.take_if(|lease| lease.peer_closed());
            #[cfg(windows)]
            if let Some(engine) = self.engine.as_mut() {
                engine.supervisor.discard_replaced_helper_pipe();
            }
        }
        self.stop_tun_for_helper_change(&session, result.as_ref().err())?;
        self.restore_tun_after_helper_change(session, "Helper upgrade")?;
        result
    }

    pub(super) fn finish_helper_uninstall(
        &mut self,
        session: Option<TunSessionContext>,
        result: Result<(), AppError>,
    ) -> Result<(), AppError> {
        if let Some(session) = session {
            if let Err(error) = &result {
                self.restore_tun_after_helper_change(
                    session,
                    &format!("Helper uninstall failed: {error}"),
                )?;
            } else {
                self.tun_failure_alert = None;
            }
        }
        result
    }

    pub(super) fn stop_tun_for_helper_change(
        &mut self,
        session: &TunSessionContext,
        install_error: Option<&AppError>,
    ) -> Result<(), AppError> {
        self.cancel_tun_recovery();
        self.optimization.invalidate();
        let cleanup = self.close_tun_lease();
        let fallback = self.restore_helper_fallback(session);
        if install_error.is_some() || cleanup.is_err() || fallback.is_err() {
            let mut detail = install_error.map_or_else(
                || "Helper change".to_owned(),
                |error| format!("Helper upgrade failed: {error}"),
            );
            if let Err(error) = cleanup {
                write!(detail, "; failed to close old TUN lease: {error}").unwrap();
            }
            return Err(self.helper_tun_failure(&detail, fallback.err()));
        }
        Ok(())
    }

    fn restore_helper_fallback(&mut self, session: &TunSessionContext) -> Result<(), AppError> {
        if self.profiles.selected().is_none() || self.engine.is_none() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "Cannot verify non-TUN core without a profile and engine",
            ));
        }
        self.restore_non_tun_core(session.baseline.clone())?;
        // With a baseline, restore_selections already checks the full runtime.
        if session.baseline.is_none() {
            let mut expected = session.settings.clone();
            expected.tun_enabled = false;
            if self.engine.as_mut().unwrap().runtime.network_settings()? != expected {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "Non-TUN settings mismatch",
                ));
            }
        }
        Ok(())
    }

    fn restore_tun_after_helper_change(
        &mut self,
        session: TunSessionContext,
        operation: &str,
    ) -> Result<(), AppError> {
        if let Err(error) =
            self.enable_tun_with_baseline(&session.settings, session.baseline.clone())
        {
            let fallback = self.restore_helper_fallback(&session);
            return Err(self.helper_tun_failure(
                &format!("{operation}; failed to re-enable TUN: {error}"),
                fallback.err(),
            ));
        }
        self.tun_failure_alert = None;
        self.log_app("info", "特权 Helper 操作后已恢复 TUN");
        Ok(())
    }

    pub(super) fn helper_tun_failure(
        &mut self,
        detail: &str,
        fallback_error: Option<AppError>,
    ) -> AppError {
        let detail = sanitize_single_line(&self.redact_tun_text(detail));
        let fallback_error =
            fallback_error.map(|error| sanitize_single_line(&self.redact_tun_text(&error.message)));
        let fallback = match &fallback_error {
            Some(error) => format!("non-TUN core recovery failed: {error}"),
            None => "non-TUN core verified".to_owned(),
        };
        let message = format!("{detail}; TUN unavailable, traffic may go direct; {fallback}");
        let alert = self.build_tun_failure_alert(
            TunFailureReason::StateVerificationFailed,
            &detail,
            &message,
            &[],
            fallback_error.as_deref(),
        );
        self.log_app("error", &message);
        self.tun_failure_alert = Some(alert);
        // A failed rollback must not be hidden as a dismissed elevation prompt.
        AppError::new(ErrorCode::PlatformFailed, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct FakeTun {
        fd: std::os::fd::OwnedFd,
        calls: Arc<std::sync::Mutex<Vec<&'static str>>>,
    }

    #[cfg(unix)]
    impl verge_helper::TunBackend for FakeTun {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn descriptor(&self, _: &str) -> Result<std::os::fd::OwnedFd, verge_helper::HelperFailure> {
            use std::os::fd::AsFd as _;
            Ok(self.fd.as_fd().try_clone_to_owned().unwrap())
        }
        fn enable_tun(
            &mut self,
            _: &verge_helper::ValidatedTun,
        ) -> Result<String, verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("prepare");
            Ok("utun7".into())
        }
        fn activate(&mut self, _: &str, _: bool) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("activate");
            Ok(())
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("release");
            Ok(())
        }
    }

    #[cfg(unix)]
    fn bind_fake_helper(
        socket: &std::path::Path,
        connections: usize,
    ) -> (
        Arc<std::sync::Mutex<Vec<&'static str>>>,
        std::thread::JoinHandle<()>,
    ) {
        use std::os::unix::net::{UnixListener, UnixStream};
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (fd, _peer) = UnixStream::pair().unwrap();
        let helper = verge_helper::shared_tun_backend(FakeTun {
            fd: fd.into(),
            calls: Arc::clone(&calls),
        });
        let worker = std::thread::spawn(move || {
            let mut handlers = Vec::with_capacity(connections);
            for _ in 0..connections {
                let (stream, _) = listener.accept().unwrap();
                let helper = Arc::clone(&helper);
                handlers.push(std::thread::spawn(move || {
                    let _ = verge_helper::serve_connection(
                        stream,
                        verge_helper::current_uid(),
                        &helper,
                    );
                }));
            }
            for handler in handlers {
                handler.join().unwrap();
            }
        });
        (calls, worker)
    }

    #[cfg(unix)]
    fn prepare_active_lease(socket: &std::path::Path) -> crate::platform::TunLease {
        let mut lease = crate::platform::TunLease::prepare(socket, false).unwrap();
        lease.activate().unwrap();
        lease
    }

    #[cfg(unix)]
    fn prepare_disconnected_lease(socket: &std::path::Path) -> crate::platform::TunLease {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::net::{UnixListener, UnixStream};
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let worker = std::thread::spawn(move || {
            // 1. Capabilities check
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = String::new();
            BufReader::new(&stream).read_line(&mut req).unwrap();
            stream
                .write_all(
                    format!(
                        "{{\"type\":\"capabilities\",\"protocol_version\":{},\"tun_lifecycle\":true,\"tun_fd_lease\":true}}\n",
                        verge_helper_protocol::PROTOCOL_VERSION
                    )
                    .as_bytes(),
                )
                .unwrap();
            // 2. LeaseTun -> send fd + TunEnabled, then immediately drop socket to simulate helper crash/disconnect.
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = String::new();
            BufReader::new(&stream).read_line(&mut req).unwrap();
            let (fd, _peer) = UnixStream::pair().unwrap();
            use std::os::fd::AsFd as _;
            verge_helper_protocol::descriptor::send(&stream, Some(fd.as_fd())).unwrap();
            stream
                .write_all(b"{\"type\":\"tun_enabled\",\"device\":\"utun8\"}\n")
                .unwrap();
            drop(stream);
        });
        let lease = crate::platform::TunLease::prepare(socket, false).unwrap();
        worker.join().unwrap();
        let _ = fs::remove_file(socket);
        lease
    }

    fn simulate_in_flight_attempt(backend: &mut Backend) -> (u64, usize, Arc<AtomicBool>) {
        let active = backend
            .tun_recovery
            .as_mut()
            .expect("expected active TUN recovery");
        let TunRecoveryPhase::Scheduled { attempt_index, .. } = active.phase else {
            panic!("expected Scheduled phase, got {:?}", active.phase);
        };
        let generation = active.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        active.phase = TunRecoveryPhase::InFlight {
            cancel: Arc::clone(&cancel),
        };
        (generation, attempt_index, cancel)
    }

    #[test]
    fn helper_change_keeps_recovery_baseline_and_surfaces_failed_uninstall_rollback() {
        let (mut backend, dir) = super::super::tests::test_backend("helper-uninstall-rollback");
        let settings = NetworkSettings {
            tun_enabled: true,
            dns_enabled: true,
            ipv6_enabled: true,
        };
        let baseline =
            RuntimeBaseline::new(RunMode::Global, settings.clone(), ProxySnapshot::default());
        backend.tun_session = Some(TunSessionContext {
            settings: settings.clone(),
            baseline: Some(baseline.clone()),
            device: "utun7".into(),
        });
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "disconnected".into(),
            Instant::now(),
        );
        let saved = backend.tun_context_for_helper_change().unwrap();
        backend.cancel_tun_recovery();
        assert_eq!(saved.baseline, Some(baseline));
        assert_eq!(saved.settings, settings);

        let canceled = AppError::new(
            ErrorCode::PermissionDenied,
            "helper uninstall canceled by user",
        );
        assert_eq!(
            backend.finish_helper_uninstall(None, Err(canceled.clone())),
            Err(canceled.clone())
        );
        assert!(backend.tun_failure_alert.is_none());
        let error = backend
            .finish_helper_uninstall(Some(saved), Err(canceled))
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("uninstall canceled"));
        assert!(error.message.contains("failed to re-enable TUN"));
        let alert = backend.initial_snapshot().tun_failure_alert.unwrap();
        assert!(alert.diagnostics.contains("fallback_core_status: failed("));
        assert_eq!(alert.attempts, 0);
        assert!(alert.backoff_seconds.is_empty());
        assert_eq!(alert.last_error, error.message);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(unix)]
    fn helper_upgrade_accepts_old_disconnect_only_after_successful_probe() {
        for probe_failed in [false, true] {
            let (mut backend, dir) = super::super::tests::test_backend("helper-upgrade-lost");
            backend.config.helper_socket = super::super::tests::temp_socket_dir()
                .join(format!("verge-upgrade-lost-{}.sock", std::process::id()));
            backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
            let saved = backend.tun_context_for_helper_change();
            assert!(saved.is_some());
            let canceled = AppError::new(ErrorCode::PermissionDenied, "helper install canceled");
            assert_eq!(
                backend.finish_helper_upgrade(saved.clone(), Err(canceled.clone())),
                Err(canceled)
            );
            assert!(backend.tun_lease.is_some());
            assert!(backend.tun_failure_alert.is_none());

            let result = if probe_failed {
                Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("probe failed: {}", backend.config.helper_socket.display()),
                ))
            } else {
                Ok(HelperStatus::Ready {
                    protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                    helper_version: Some("0.2.0".into()),
                    bundled_version: Some("0.2.0".into()),
                    upgrade_available: false,
                })
            };
            let error = backend.finish_helper_upgrade(saved, result).unwrap_err();
            assert_eq!(
                error.message.contains("failed to close old TUN lease"),
                probe_failed
            );
            assert!(error.message.contains("non-TUN core recovery failed"));
            assert_eq!(error.message.contains("probe failed"), probe_failed);
            assert!(
                !error
                    .message
                    .contains(&backend.config.helper_socket.display().to_string())
            );
            assert!(backend.tun_lease.is_none());
            let alert = backend.initial_snapshot().tun_failure_alert.unwrap();
            assert_eq!(
                alert.last_error.contains("failed to close old TUN lease"),
                probe_failed
            );
            assert_eq!(alert.last_error.contains("probe failed"), probe_failed);
            assert!(alert.diagnostics.contains("fallback_core_status: failed("));
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
    fn verified_upgrade_reaches_tun_restore_after_old_socket_closes() {
        let (_dir, mut config) = super::super::runtime_tests::fixture();
        config.binary = env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN").into();
        let mut backend = Backend::new(config).unwrap();
        backend
            .update_core_network(crate::domain::CoreNetworkSettings {
                mixed_port: available_controller().unwrap().port(),
                dns_override: true,
                dns_yaml: "enable: true\nnameserver: [127.0.0.1]\n".into(),
                ..Default::default()
            })
            .unwrap();
        backend.start_first_run_profile().unwrap();
        backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
        let saved = backend.tun_context_for_helper_change();
        let ready = HelperStatus::Ready {
            protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
            helper_version: Some("0.1.2".into()),
            bundled_version: Some("0.1.2".into()),
            upgrade_available: false,
        };
        // No actual privileged service in this fixture. The re-enable attempt
        // must be reached, then fail explicitly and leave a verified fallback.
        let error = backend.finish_helper_upgrade(saved, Ok(ready)).unwrap_err();
        assert!(error.message.contains("failed to re-enable TUN"), "{error}");
        assert!(!error.message.contains("failed to close old TUN lease"));
        assert!(backend.tun_failure_alert.is_some());
        assert!(!backend.tun_baseline().unwrap().network.tun_enabled);
        backend.shutdown();
    }

    #[test]
    #[cfg(unix)]
    fn tun_quiet_recovery_follows_1_3_5_second_nonblocking_backoff_and_succeeds_quietly() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-backoff-succeed");
        backend.config.helper_socket = super::super::tests::temp_socket_dir()
            .join(format!("verge-tun-backoff-ok-{}.sock", std::process::id()));
        backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));

        let t0 = Instant::now();
        assert_eq!(
            backend.poll_at(t0).unwrap(),
            TunPollAction::RecoveryScheduled
        );
        assert!(backend.tun_lease.is_none(), "broken lease must be released");
        assert!(
            backend.tun_failure_alert.is_none(),
            "first detection must stay quiet"
        );
        assert!(backend.tun_recovery_active());

        // Attempt 1 is due after exactly 1s.
        assert_eq!(
            backend.poll_at(t0 + Duration::from_millis(999)).unwrap(),
            TunPollAction::None
        );
        assert_eq!(
            backend.poll_at(t0 + Duration::from_secs(1)).unwrap(),
            TunPollAction::LaunchRecoveryAttempt
        );
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        assert_eq!(attempt_index, 0);
        let t1 = t0 + Duration::from_secs(1);
        assert!(matches!(
            backend.finish_tun_recovery_attempt(
                TunRecoveryCompletion {
                    generation,
                    attempt_index: 0,
                    engine: None,
                    result: Err(AppError::new(
                        ErrorCode::PlatformFailed,
                        "helper restarting"
                    )),
                },
                t1,
            ),
            TunRecoveryOutcome::RetryScheduled
        ));
        assert!(
            backend.tun_failure_alert.is_none(),
            "failed attempt 1 must stay quiet"
        );

        // Attempt 2 is due after exactly 3s.
        assert_eq!(
            backend.poll_at(t1 + Duration::from_millis(2_999)).unwrap(),
            TunPollAction::None
        );
        assert_eq!(
            backend.poll_at(t1 + Duration::from_secs(3)).unwrap(),
            TunPollAction::LaunchRecoveryAttempt
        );
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        assert_eq!(attempt_index, 1);
        let t2 = t1 + Duration::from_secs(3);
        assert!(matches!(
            backend.finish_tun_recovery_attempt(
                TunRecoveryCompletion {
                    generation,
                    attempt_index: 1,
                    engine: None,
                    result: Err(AppError::new(
                        ErrorCode::PlatformFailed,
                        "helper still starting"
                    )),
                },
                t2,
            ),
            TunRecoveryOutcome::RetryScheduled
        ));
        assert!(
            backend.tun_failure_alert.is_none(),
            "failed attempt 2 must stay quiet"
        );

        // Attempt 3 is due after exactly 5s and succeeds quietly.
        assert_eq!(
            backend.poll_at(t2 + Duration::from_millis(4_999)).unwrap(),
            TunPollAction::None
        );
        assert_eq!(
            backend.poll_at(t2 + Duration::from_secs(5)).unwrap(),
            TunPollAction::LaunchRecoveryAttempt
        );
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        assert_eq!(attempt_index, 2);
        let (calls, worker) = bind_fake_helper(&backend.config.helper_socket, 2);
        let recovered_lease = prepare_active_lease(&backend.config.helper_socket);
        let recovered_settings = NetworkSettings {
            tun_enabled: true,
            dns_enabled: true,
            ipv6_enabled: false,
        };
        let outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation,
                attempt_index: 2,
                engine: None,
                result: Ok((recovered_lease, recovered_settings.clone(), None)),
            },
            t2 + Duration::from_secs(5),
        );
        assert!(matches!(
            outcome,
            TunRecoveryOutcome::Recovered(actual) if actual == recovered_settings
        ));
        assert!(!backend.tun_recovery_active());
        assert!(backend.tun_lease.is_some());
        assert!(
            backend.tun_failure_alert.is_none(),
            "successful recovery must never raise a failure alert"
        );

        // Clean up active fake lease before joining worker.
        backend.tun_lease.take().unwrap().release().unwrap();
        worker.join().unwrap();
        assert_eq!(*calls.lock().unwrap(), ["prepare", "activate", "release"]);
        let _ = fs::remove_file(&backend.config.helper_socket);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_reload_waits_for_tun_before_returning_to_the_recovery_poll() {
        use crate::platform::TunLease;
        use std::io::{BufRead, BufReader, Write as _};
        use std::net::TcpStream;

        let (mut backend, dir) = super::super::tests::test_backend("windows-tun-reload");
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = proxy.local_addr().unwrap().port();
        let controller = TcpListener::bind("127.0.0.1:0").unwrap();
        backend.config.controller = controller.local_addr().unwrap();
        let path = dir.join("runtime.yaml");
        fs::write(
            &path,
            format!("mixed-port: {port}\ntun: {{enable: true, device: Verge}}\n"),
        )
        .unwrap();
        let mut supervisor = CoreSupervisor::new(
            MihomoConfig {
                binary: std::env::current_exe().unwrap(),
                working_dir: dir.clone(),
                controller: backend.config.controller,
                secret: backend.config.secret.clone(),
                max_restarts: 0,
                restart_backoff: Duration::ZERO,
                stop_timeout: Duration::ZERO,
                log_capacity: 8,
            },
            path,
        )
        .unwrap();
        supervisor.set_test_managed_tun("Verge");
        backend.tun_lease = Some(TunLease::managed_marker("Verge"));

        // The proxy listener and /version are ready throughout. Publish the
        // leased adapter on the third /configs read, then simulate a real loss.
        let ready = Arc::new(AtomicBool::new(false));
        let published = ready.clone();
        let server = std::thread::spawn(move || {
            let mut reads = 0;
            loop {
                let (mut stream, _) = controller.accept().unwrap();
                let mut request = BufReader::new(&stream).lines();
                let Some(line) = request.next() else { break };
                let line = line.unwrap();
                for header in request {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                let body = match line.split_whitespace().nth(1) {
                    Some("/version") => r#"{"version":"1.19.36"}"#,
                    Some("/configs") => {
                        reads += 1;
                        match reads {
                            2 => r#"{"tun":{"enable":true,"device":"Other"}}"#,
                            3 | 4 => {
                                published.store(true, Ordering::Release);
                                r#"{"tun":{"enable":true,"device":"Verge"}}"#
                            }
                            _ => r#"{"tun":{"enable":false,"device":"Verge"}}"#,
                        }
                    }
                    _ => r#"{}"#,
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        SupervisorControl::new(&mut supervisor, Duration::from_secs(3))
            .health()
            .unwrap();
        backend.engine = Some(Engine {
            supervisor,
            runtime: backend.config.build_runtime().unwrap(),
        });
        let ready_at_return = ready.load(Ordering::Acquire);
        let first = backend.poll_at(Instant::now()).unwrap();
        let second = backend.poll_at(Instant::now()).unwrap();
        drop(TcpStream::connect(backend.config.controller).unwrap());
        server.join().unwrap();
        let reason = backend.tun_recovery.as_ref().map(|r| r.reason);
        backend.cancel_tun_recovery();
        drop(backend);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(first, TunPollAction::None);
        assert!(
            ready_at_return,
            "reload completed before the leased device was ready"
        );
        assert_eq!(second, TunPollAction::RecoveryScheduled);
        assert_eq!(reason, Some(TunFailureReason::StateVerificationFailed));
    }

    #[test]
    #[cfg(unix)]
    fn tun_recovery_classifies_helper_disconnect_core_exit_and_state_verification_failure() {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::net::UnixListener;

        // 1. HelperDisconnected
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-reason-helper");
            backend.config.helper_socket = super::super::tests::temp_socket_dir().join(format!(
                "verge-tun-reason-helper-{}.sock",
                std::process::id()
            ));
            backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
            assert_eq!(
                backend.poll_at(Instant::now()).unwrap(),
                TunPollAction::RecoveryScheduled
            );
            assert_eq!(
                backend.tun_recovery.as_ref().unwrap().reason,
                TunFailureReason::HelperDisconnected
            );
            let _ = fs::remove_dir_all(dir);
        }

        // 2. ManagedCoreExited (helper is Ready, lease connected, but supervisor is Stopped/not Running)
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-reason-core");
            backend.config.helper_socket = super::super::tests::temp_socket_dir()
                .join(format!("verge-tun-reason-core-{}.sock", std::process::id()));
            // 2 calls for prepare_active_lease (capabilities + lease) + 2 calls for helper_status (status + capabilities)
            let (_calls, worker) = bind_fake_helper(&backend.config.helper_socket, 4);
            backend.tun_lease = Some(prepare_active_lease(&backend.config.helper_socket));
            // Engine is None (not Running), while helper answers Ready -> ManagedCoreExited.
            assert_eq!(
                backend.poll_at(Instant::now()).unwrap(),
                TunPollAction::RecoveryScheduled
            );
            assert_eq!(
                backend.tun_recovery.as_ref().unwrap().reason,
                TunFailureReason::ManagedCoreExited
            );
            worker.join().unwrap();
            let _ = fs::remove_file(&backend.config.helper_socket);
            let _ = fs::remove_dir_all(dir);
        }

        // 3. StateVerificationFailed (lease connected, supervisor Running, controller reports tun.enable=false)
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-reason-verify");
            let short_dir = super::super::tests::temp_socket_dir()
                .join(format!("verge-tun-v-{}", std::process::id()));
            let _ = fs::remove_dir_all(&short_dir);
            fs::create_dir_all(&short_dir).unwrap();
            backend.config.data_dir = short_dir.clone();
            backend.config.helper_socket = super::super::tests::temp_socket_dir().join(format!(
                "verge-tun-reason-verify-{}.sock",
                std::process::id()
            ));
            let (_calls, helper_worker) = bind_fake_helper(&backend.config.helper_socket, 2);
            backend.tun_lease = Some(prepare_active_lease(&backend.config.helper_socket));

            // Create a running sleep child via CoreSupervisor and a mock Unix controller returning tun.enable=false.
            let script = dir.join("sleep-core.sh");
            fs::write(
                &script,
                "#!/bin/sh\ntrap 'exit 0' TERM\nwhile true; do sleep 1; done\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let dummy_cfg = dir.join("runtime.yaml");
            fs::write(&dummy_cfg, "mode: rule\n").unwrap();
            let mut supervisor = crate::mihomo::CoreSupervisor::new(
                crate::mihomo::MihomoConfig {
                    binary: script,
                    working_dir: dir.clone(),
                    controller: backend.config.controller,
                    secret: backend.config.secret.clone(),
                    max_restarts: 0,
                    restart_backoff: Duration::from_millis(50),
                    stop_timeout: Duration::from_millis(500),
                    log_capacity: 16,
                },
                dummy_cfg,
            )
            .unwrap();
            supervisor.start().unwrap();
            let internal_sock = backend.config.internal_socket();
            fs::create_dir_all(internal_sock.parent().unwrap()).unwrap();
            let _ = fs::remove_file(&internal_sock);
            let ctrl_listener = UnixListener::bind(&internal_sock).unwrap();
            let ctrl_worker = std::thread::spawn(move || {
                // Accept up to 4 requests (verify_tun + best-effort tun_baseline calls)
                ctrl_listener.set_nonblocking(true).unwrap();
                let deadline = Instant::now() + Duration::from_secs(2);
                let mut handled = 0;
                while Instant::now() < deadline && handled < 4 {
                    match ctrl_listener.accept() {
                        Ok((mut stream, _)) => {
                            handled += 1;
                            let mut reader = BufReader::new(stream.try_clone().unwrap());
                            let mut line = String::new();
                            let _ = reader.read_line(&mut line);
                            loop {
                                let mut hdr = String::new();
                                if reader.read_line(&mut hdr).unwrap_or(0) == 0 || hdr == "\r\n" {
                                    break;
                                }
                            }
                            let body = if line.starts_with("GET /proxies") {
                                r#"{"proxies":{}}"#
                            } else {
                                r#"{"mode":"rule","ipv6":false,"dns":{"enable":true},"tun":{"enable":false,"device":"utun7"}}"#
                            };
                            let _ = write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            let runtime = backend.config.build_runtime().unwrap();
            backend.engine = Some(Engine {
                supervisor,
                runtime,
            });

            assert_eq!(
                backend.poll_at(Instant::now()).unwrap(),
                TunPollAction::RecoveryScheduled
            );
            assert_eq!(
                backend.tun_recovery.as_ref().unwrap().reason,
                TunFailureReason::StateVerificationFailed
            );

            backend.cancel_tun_recovery();
            let _ = backend.engine.take();
            ctrl_worker.join().unwrap();
            helper_worker.join().unwrap();
            let _ = fs::remove_file(&backend.config.helper_socket);
            let _ = fs::remove_dir_all(&short_dir);
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    #[cfg(unix)]
    fn tun_recovery_exhaustion_redacts_secrets_and_notifies_bilingually() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-exhaust-redact");
        backend.config.secret = "ctrl-top-secret-xyz".into();
        backend.config.helper_socket = super::super::tests::temp_socket_dir()
            .join(format!("verge-tun-exhaust-{}.sock", std::process::id()));

        let remote_url = "https://sub.example.invalid/feed?token=sub-secret-999";
        let pid = ProfileId::parse("remote-sub").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    pid.clone(),
                    "Remote Sub",
                    crate::domain::ProfileSource::Remote {
                        url: remote_url.into(),
                    },
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        backend.profiles.select(&pid).unwrap();

        let mut net = crate::domain::CoreNetworkSettings::default();
        net.external_controller.secret = "ext-ctrl-secret-777".into();
        backend.profiles.set_network_override(Some(net)).unwrap();

        backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));

        let home = env::var("HOME").unwrap_or_else(|_| "/Users/example".into());
        let data_dir_str = backend.config.data_dir.display().to_string();
        let leaky_error = format!(
            "connect failed at {data_dir_str}/helper.sock for {home}/Library secret=ctrl-top-secret-xyz ext=ext-ctrl-secret-777 url={remote_url} Authorization: Bearer bearer-leak-555\nmultiline\ttrace"
        );
        backend.log_app("error", leaky_error.clone());

        let t0 = Instant::now();
        assert_eq!(
            backend.poll_at(t0).unwrap(),
            TunPollAction::RecoveryScheduled
        );

        // Exhaust all 3 attempts: 1s, 3s, 5s.
        let mut cursor = t0;
        let mut exhausted_alert = None;
        for (idx, expected_delay) in TUN_RECOVERY_BACKOFFS.iter().enumerate() {
            cursor += *expected_delay;
            assert_eq!(
                backend.poll_at(cursor).unwrap(),
                TunPollAction::LaunchRecoveryAttempt
            );
            let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
            assert_eq!(attempt_index, idx);
            let outcome = backend.finish_tun_recovery_attempt(
                TunRecoveryCompletion {
                    generation,
                    attempt_index: idx,
                    engine: None,
                    result: Err(AppError::new(
                        ErrorCode::PlatformFailed,
                        leaky_error.clone(),
                    )),
                },
                cursor,
            );
            if idx + 1 < TUN_RECOVERY_BACKOFFS.len() {
                assert!(matches!(outcome, TunRecoveryOutcome::RetryScheduled));
                assert!(backend.tun_failure_alert.is_none());
            } else {
                let TunRecoveryOutcome::Exhausted {
                    alert,
                    network_settings,
                } = outcome
                else {
                    panic!("expected Exhausted after 3rd failure, got {outcome:?}");
                };
                assert!(
                    network_settings.is_some_and(|s| !s.tun_enabled),
                    "fallback network settings must report tun_enabled=false"
                );
                exhausted_alert = Some(alert);
            }
        }

        let alert = exhausted_alert.expect("exhausted alert");
        assert_eq!(backend.tun_failure_alert.as_ref(), Some(&alert));
        assert_eq!(alert.reason, TunFailureReason::HelperDisconnected);
        assert_eq!(alert.attempts, 3);
        assert_eq!(alert.backoff_seconds, vec![1, 3, 5]);

        // Initial snapshot must carry the persistent alert so reopening GUI shows it.
        let snapshot = backend.initial_snapshot();
        assert_eq!(snapshot.tun_failure_alert.as_ref(), Some(&alert));
        assert!(
            snapshot
                .capabilities
                .iter()
                .any(|cap| cap == crate::ipc::protocol::TUN_RECOVERY_V1)
        );

        // Verify thorough redaction in diagnostics and alert fields.
        for field in [&alert.initial_detail, &alert.last_error, &alert.diagnostics] {
            assert!(
                !field.contains("ctrl-top-secret-xyz"),
                "leaked controller secret: {field}"
            );
            assert!(
                !field.contains("ext-ctrl-secret-777"),
                "leaked ext secret: {field}"
            );
            assert!(
                !field.contains("sub-secret-999"),
                "leaked sub token: {field}"
            );
            assert!(!field.contains(remote_url), "leaked remote URL: {field}");
            assert!(
                !field.contains("bearer-leak-555"),
                "leaked bearer token: {field}"
            );
            assert!(!field.contains(&data_dir_str), "leaked data_dir: {field}");
            if !home.is_empty() && home != "/" {
                assert!(!field.contains(&home), "leaked HOME path: {field}");
            }
        }
        assert!(alert.diagnostics.contains("reason: helper_disconnected"));
        assert!(
            alert
                .diagnostics
                .contains("recovery_attempts: 3 (backoff_seconds: 1, 3, 5)")
        );
        assert!(alert.diagnostics.contains("no Kill Switch"));
        assert!(alert.diagnostics.contains("suggested_action_en:"));
        assert!(alert.diagnostics.contains("suggested_action_zh:"));

        // Verify bilingual notifications are single-line (no control chars) and mention reason + direct traffic.
        for (lang, expected_reason, expected_direct) in [
            ("en", "Privileged helper disconnected", "direct"),
            ("zh-CN", "特权 Helper 连接已断开", "直连"),
        ] {
            let mut captured = None;
            notify_tun_failure(
                |title, body| {
                    assert!(!title.chars().any(char::is_control));
                    assert!(!body.chars().any(char::is_control));
                    captured = Some((title.to_owned(), body.to_owned()));
                    Ok(())
                },
                lang,
                &alert,
            )
            .unwrap();
            let mut startup = alert.clone();
            startup.attempts = 0;
            let (_, startup_body) = format_tun_failure_notification(lang, &startup);
            assert!(startup_body.contains(expected_direct));
            assert!(startup_body.contains(if lang == "en" { "startup" } else { "启动" }));
            assert!(!startup_body.contains('0'));
            let (_title, body) = captured.unwrap();
            assert!(
                body.contains(expected_reason),
                "missing reason in {lang}: {body}"
            );
            assert!(
                body.contains(expected_direct),
                "missing direct warning in {lang}: {body}"
            );
            assert!(
                body.contains('3'),
                "missing attempt count in {lang}: {body}"
            );
        }

        // Dismissing clears the persistent alert in Backend and InitialSnapshot.
        assert!(backend.dismiss_tun_failure_alert());
        assert!(backend.tun_failure_alert.is_none());
        assert!(backend.initial_snapshot().tun_failure_alert.is_none());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(unix)]
    fn explicit_disable_uninstall_and_quit_never_restart_tun_and_reject_stale_worker() {
        // 1. Helper uninstall during scheduled backoff cancels recovery and never restarts.
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-cancel-uninstall");
            backend.config.helper_socket = super::super::tests::temp_socket_dir().join(format!(
                "verge-tun-cancel-uninstall-{}.sock",
                std::process::id()
            ));
            backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
            let t0 = Instant::now();
            assert_eq!(
                backend.poll_at(t0).unwrap(),
                TunPollAction::RecoveryScheduled
            );
            assert!(backend.tun_recovery_active());

            // No profile or engine in this fixture: do not claim a verified fallback.
            let session = backend.tun_context_for_helper_change().unwrap();
            let error = backend
                .stop_tun_for_helper_change(&session, None)
                .unwrap_err();
            assert!(error.message.contains("non-TUN core recovery failed"));
            assert!(!backend.tun_recovery_active());
            assert!(backend.tun_lease.is_none());
            assert_eq!(
                backend.poll_at(t0 + Duration::from_secs(60)).unwrap(),
                TunPollAction::None
            );
            let _ = fs::remove_dir_all(dir);
        }

        // 2. QuitApplication during scheduled backoff cancels recovery and poll never launches.
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-cancel-quit");
            backend.config.helper_socket = super::super::tests::temp_socket_dir()
                .join(format!("verge-tun-cancel-quit-{}.sock", std::process::id()));
            backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
            let t0 = Instant::now();
            assert_eq!(
                backend.poll_at(t0).unwrap(),
                TunPollAction::RecoveryScheduled
            );

            backend
                .execute_profile(AppCommand::QuitApplication)
                .unwrap();
            assert!(backend.quit_requested);
            assert!(!backend.tun_recovery_active());
            assert_eq!(
                backend.poll_at(t0 + Duration::from_secs(60)).unwrap(),
                TunPollAction::None
            );
            let _ = fs::remove_dir_all(dir);
        }

        // 3. Explicit disable during in-flight attempt flips cancel flag AND rejects a late Ok(lease),
        //    immediately releasing that lease without restarting TUN.
        {
            let (mut backend, dir) = super::super::tests::test_backend("tun-cancel-inflight");
            backend.config.helper_socket = super::super::tests::temp_socket_dir().join(format!(
                "verge-tun-cancel-inflight-{}.sock",
                std::process::id()
            ));
            backend.tun_lease = Some(prepare_disconnected_lease(&backend.config.helper_socket));
            let t0 = Instant::now();
            assert_eq!(
                backend.poll_at(t0).unwrap(),
                TunPollAction::RecoveryScheduled
            );
            assert_eq!(
                backend.poll_at(t0 + Duration::from_secs(1)).unwrap(),
                TunPollAction::LaunchRecoveryAttempt
            );
            let (generation, attempt_index, cancel) = simulate_in_flight_attempt(&mut backend);
            assert!(backend.tun_recovery_in_flight());

            // User explicitly disables / cancels while attempt is in flight.
            backend.cancel_tun_recovery();
            assert!(cancel.load(Ordering::SeqCst), "cancel flag must be set");
            assert!(!backend.tun_recovery_active());

            // Even if the worker had already obtained a lease before seeing cancel,
            // finish_tun_recovery_attempt MUST release it and NOT install it.
            let (calls, worker) = bind_fake_helper(&backend.config.helper_socket, 2);
            let late_lease = prepare_active_lease(&backend.config.helper_socket);
            let outcome = backend.finish_tun_recovery_attempt(
                TunRecoveryCompletion {
                    generation,
                    attempt_index,
                    engine: None,
                    result: Ok((
                        late_lease,
                        NetworkSettings {
                            tun_enabled: true,
                            dns_enabled: true,
                            ipv6_enabled: false,
                        },
                        None,
                    )),
                },
                t0 + Duration::from_secs(2),
            );
            assert!(matches!(outcome, TunRecoveryOutcome::None));
            assert!(backend.tun_lease.is_none());
            assert!(backend.tun_failure_alert.is_none());
            worker.join().unwrap();
            assert_eq!(*calls.lock().unwrap(), ["prepare", "activate", "release"]);
            let _ = fs::remove_file(&backend.config.helper_socket);
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn session_end_records_interruption_before_the_worker_returns() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-session-end");
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "test".into(),
            Instant::now(),
        );
        simulate_in_flight_attempt(&mut backend);
        backend.record_tun_interruption_on_exit();
        assert!(backend.interrupted_recovery_path().is_file());
        assert!(backend.tun_recovery_in_flight());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn interrupt_keeps_engine_handoff_pending_until_the_worker_returns() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-handoff");
        let now = Instant::now();
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "disconnected".into(),
            now,
        );
        let (generation, attempt_index, cancel) = simulate_in_flight_attempt(&mut backend);
        backend.interrupt_tun_attempt();
        assert!(cancel.load(Ordering::SeqCst));
        assert!(backend.tun_recovery_in_flight());
        let outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation,
                attempt_index,
                engine: None,
                result: Err(check_cancelled(&cancel).unwrap_err()),
            },
            now,
        );
        assert!(matches!(outcome, TunRecoveryOutcome::None));
        assert!(!backend.tun_recovery_in_flight());
        // The IPC client disconnected before the queued request could be handled.
        assert_eq!(backend.poll_at(now).unwrap(), TunPollAction::None);
        assert_eq!(
            backend
                .poll_at(now + TUN_RECOVERY_BACKOFFS[attempt_index])
                .unwrap(),
            TunPollAction::LaunchRecoveryAttempt
        );
        assert!(backend.tun_failure_alert.is_none());
        // A delivered quit still cancels the retry and records the interruption.
        backend
            .execute_profile(AppCommand::QuitApplication)
            .unwrap();
        assert!(backend.interrupted_recovery_path().is_file());
        assert!(!backend.tun_recovery_active());
        assert_eq!(
            backend.poll_at(now + Duration::from_secs(60)).unwrap(),
            TunPollAction::None
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn in_flight_recovery_event_routing_cancels_on_explicit_stop_and_keeps_realtime_unblocked() {
        let make_ipc = |request: UiRequest| {
            DaemonEvent::Ipc(IpcServerEvent::Request {
                conn_id: 1,
                envelope: Box::new(UiRequestEnvelope {
                    request_id: 1,
                    operation_id: 1,
                    operation_index: 0,
                    operation_len: 1,
                    context: crate::domain::CommandContext {
                        actor: crate::domain::CommandActor::UserInterface,
                        approval: None,
                    },
                    request,
                }),
            })
        };

        assert!(!deferred_while_in_flight(&DaemonEvent::RealtimeTick));
        assert!(!deferred_while_in_flight(&DaemonEvent::Tray(
            TrayCommand::ShowMainWindow
        )));
        assert!(!deferred_while_in_flight(&DaemonEvent::Tray(
            TrayCommand::Quit
        )));
        assert!(deferred_while_in_flight(&DaemonEvent::PollTick));

        for event in [
            make_ipc(UiRequest::Profile(AppCommand::UpdateCoreNetworkSettings {
                settings: Default::default(),
            })),
            make_ipc(UiRequest::Profile(AppCommand::SelectProfile {
                id: ProfileId::parse("example").unwrap(),
            })),
            DaemonEvent::Tray(TrayCommand::RestartCore),
            DaemonEvent::Tray(TrayCommand::SelectProfile(
                ProfileId::parse("example").unwrap(),
            )),
        ] {
            assert!(!cancels_in_flight_recovery(&event));
            assert!(deferred_while_in_flight(&event));
        }

        let disable_tun = make_ipc(UiRequest::Runtime(RuntimeCommand::SetNetworkSettings {
            settings: NetworkSettings {
                tun_enabled: false,
                dns_enabled: true,
                ipv6_enabled: false,
            },
        }));
        assert!(cancels_in_flight_recovery(&disable_tun));
        assert!(deferred_while_in_flight(&disable_tun));

        let uninstall = make_ipc(UiRequest::Profile(AppCommand::UninstallHelper));
        assert!(cancels_in_flight_recovery(&uninstall));
        assert!(deferred_while_in_flight(&uninstall));

        let quit = make_ipc(UiRequest::Profile(AppCommand::QuitApplication));
        assert!(cancels_in_flight_recovery(&quit));
        assert!(!deferred_while_in_flight(&quit));

        assert!(cancels_in_flight_recovery(&DaemonEvent::Tray(
            TrayCommand::Quit
        )));
        assert!(!cancels_in_flight_recovery(&DaemonEvent::RealtimeTick));
    }

    #[test]
    fn capture_changes_do_not_start_a_core_during_tun_recovery() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-capture");
        backend.start_first_run_profile().unwrap_err();
        let now = Instant::now();
        backend.begin_tun_recovery(TunFailureReason::HelperDisconnected, "test".into(), now);
        let original = backend.settings.get().tap.clone();
        let mut config = original.clone();
        config.clear_on_start = !config.clear_on_start;
        let error = backend.start_tap(config).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains("TUN"));
        assert_eq!(backend.settings.get().tap, original);
        backend.stop_tap().unwrap();
        assert_eq!(
            backend.poll_at(now + TUN_RECOVERY_BACKOFFS[0]).unwrap(),
            TunPollAction::LaunchRecoveryAttempt
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn configuration_writes_preserve_scheduled_tun_recovery() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-config-write");
        // The test backend has no sidecar, but keeps the selected profile.
        backend.start_first_run_profile().unwrap_err();
        let id = backend.profiles.selected().unwrap().clone();
        let old = backend.profiles.network_settings().unwrap();
        let mut settings = old.clone();
        settings.mixed_port = 17777;
        let now = Instant::now();
        backend.begin_tun_recovery(TunFailureReason::HelperDisconnected, "test".into(), now);
        let generation = backend.tun_recovery_generation;
        for request in [
            AppCommand::UpdateCoreNetworkSettings { settings },
            AppCommand::SelectProfile { id: id.clone() },
            AppCommand::UpdateProfileYaml {
                id,
                yaml: "mode: global\n".into(),
            },
        ] {
            let error = backend.execute_profile(request).unwrap_err();
            assert_eq!(error.code, ErrorCode::Conflict);
            assert!(error.message.contains("TUN"));
            assert_eq!(backend.profiles.network_settings().unwrap(), old);
            assert_eq!(backend.tun_recovery_generation, generation);
            assert_eq!(
                backend.poll_at(now + TUN_RECOVERY_BACKOFFS[0]).unwrap(),
                TunPollAction::LaunchRecoveryAttempt
            );
        }
        backend
            .execute_profile(AppCommand::QuitApplication)
            .unwrap();
        assert!(backend.interrupted_recovery_path().is_file());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn agent_cannot_enable_tun_or_opt_into_startup_restore() {
        assert!(!is_agent_allowed(&UiRequest::Runtime(
            RuntimeCommand::SetNetworkSettings {
                settings: NetworkSettings {
                    tun_enabled: true,
                    ..Default::default()
                },
            }
        )));
        assert!(!is_agent_allowed(&UiRequest::Profile(
            AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    restore_tun_on_startup: true,
                    ..Default::default()
                },
            }
        )));
    }

    #[cfg(unix)]
    #[test]
    fn startup_tun_requires_opt_in_same_profile_and_a_live_lease() {
        let (_dir, config) = super::super::runtime_tests::fixture();
        let mut backend = Backend::new(config).unwrap();
        backend.start_first_run_profile().unwrap_err();
        let socket = &backend.config.helper_socket;
        let (_, worker) = bind_fake_helper(socket, 2);
        backend.tun_lease = Some(prepare_active_lease(socket));
        assert!(!backend.settings.get().restore_tun_on_startup);
        backend.record_tun_on_clean_exit();
        backend.consume_tun_startup_record();
        assert!(backend.startup_tun_profile.is_none());

        let mut settings = backend.settings.get().clone();
        settings.restore_tun_on_startup = true;
        backend.settings.update(settings.clone()).unwrap();
        backend.record_tun_on_clean_exit();
        backend.consume_tun_startup_record();
        assert_eq!(
            backend.startup_tun_profile.take().as_ref(),
            backend.profiles.selected()
        );
        backend.consume_tun_startup_record();
        assert!(backend.startup_tun_profile.is_none());

        backend.record_tun_on_clean_exit();
        let other = ProfileId::parse("other").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    other.clone(),
                    "Other",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        backend.profiles.select(&other).unwrap();
        backend.consume_tun_startup_record();
        assert!(backend.startup_tun_profile.is_none());
        backend.tun_lease.take().unwrap().release().unwrap();
        worker.join().unwrap();
        backend.record_tun_on_clean_exit();
        backend.consume_tun_startup_record();
        assert!(backend.startup_tun_profile.is_none());
        settings.reset_scope(crate::domain::SettingsScope::Network);
        assert!(!settings.restore_tun_on_startup);
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
    fn startup_tun_restore_without_helper_warns_once_and_keeps_normal_core() {
        let (_dir, mut config) = super::super::runtime_tests::fixture();
        config.binary = env::var_os("MIHOMO_BIN").unwrap().into();
        let mut backend = Backend::new(config.clone()).unwrap();
        backend
            .update_core_network(crate::domain::CoreNetworkSettings {
                mixed_port: available_controller().unwrap().port(),
                dns_override: true,
                dns_yaml: "enable: true\nnameserver: [127.0.0.1]\n".into(),
                ..Default::default()
            })
            .unwrap();
        backend.start_first_run_profile().unwrap();
        let mut settings = backend.settings.get().clone();
        settings.restore_tun_on_startup = true;
        backend.settings.update(settings).unwrap();
        let (_, worker) = bind_fake_helper(&config.helper_socket, 2);
        backend.tun_lease = Some(prepare_active_lease(&config.helper_socket));
        backend.cancel_tun_recovery_on_exit();
        backend.shutdown();
        worker.join().unwrap();
        fs::remove_file(&config.helper_socket).unwrap();
        let mut restarted = Backend::new(config.clone()).unwrap();
        assert!(restarted.tun_failure_alert.is_some());
        assert!(!restarted.tun_baseline().unwrap().network.tun_enabled);
        restarted.shutdown();
        let mut next = Backend::new(config).unwrap();
        assert!(next.tun_failure_alert.is_none());
        assert!(!next.tun_baseline().unwrap().network.tun_enabled);
        next.shutdown();
    }

    #[test]
    fn interrupted_tun_recovery_prompts_after_restart_without_reenabling() {
        let (mut backend, dir) = super::super::tests::test_backend("interrupted-tun");
        backend.begin_tun_recovery(
            TunFailureReason::StateVerificationFailed,
            "test detail".into(),
            Instant::now(),
        );
        backend
            .execute_profile(AppCommand::QuitApplication)
            .unwrap();
        let mut restarted = Backend::new(backend.config.clone()).unwrap();
        let alert = restarted.initial_snapshot().tun_failure_alert.unwrap();
        assert_eq!(alert.reason, TunFailureReason::RecoveryInterrupted);
        assert!(!alert.diagnostics.contains("test detail"));
        assert!(restarted.tun_lease.is_none());
        assert!(!restarted.tun_recovery_active());
        assert!(restarted.dismiss_tun_failure_alert());
        restarted.cancel_tun_recovery_on_exit();
        let reopened = Backend::new(backend.config.clone()).unwrap();
        assert!(reopened.tun_failure_alert.is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tun_recovery_state_machine_redaction_and_bilingual_notifications_work_on_all_platforms() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-cross-platform");
        backend.config.secret = "win-ctrl-secret-123".into();
        let remote_url = "https://sub.example.invalid/clash?token=win-sub-456";
        let pid = ProfileId::parse("cross-sub").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    pid.clone(),
                    "Cross Sub",
                    crate::domain::ProfileSource::Remote {
                        url: remote_url.into(),
                    },
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        backend.profiles.select(&pid).unwrap();

        let data_dir_str = backend.config.data_dir.display().to_string();
        let t0 = Instant::now();
        backend.begin_tun_recovery(
            TunFailureReason::ManagedCoreExited,
            format!("core exited in {data_dir_str} secret=win-ctrl-secret-123 {remote_url}"),
            t0,
        );
        assert!(backend.tun_recovery_active());
        assert!(backend.tun_failure_alert.is_none());

        // Verify 1s -> 3s -> 5s backoff schedule without any Unix-only helper socket.
        let mut cursor = t0;
        let mut final_alert = None;
        for (idx, delay) in TUN_RECOVERY_BACKOFFS.iter().enumerate() {
            assert_eq!(
                backend
                    .poll_at(cursor + *delay - Duration::from_millis(1))
                    .unwrap(),
                TunPollAction::None
            );
            cursor += *delay;
            assert_eq!(
                backend.poll_at(cursor).unwrap(),
                TunPollAction::LaunchRecoveryAttempt
            );
            let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
            assert_eq!(attempt_index, idx);
            let outcome = backend.finish_tun_recovery_attempt(
                TunRecoveryCompletion {
                    generation,
                    attempt_index: idx,
                    engine: None,
                    result: Err(AppError::new(
                        ErrorCode::CoreUnavailable,
                        format!(
                            "attempt {} failed: Authorization: Bearer tok-789\nline2",
                            idx + 1
                        ),
                    )),
                },
                cursor,
            );
            if idx + 1 < TUN_RECOVERY_BACKOFFS.len() {
                assert!(matches!(outcome, TunRecoveryOutcome::RetryScheduled));
                assert!(backend.tun_failure_alert.is_none());
            } else {
                let TunRecoveryOutcome::Exhausted { alert, .. } = outcome else {
                    panic!("expected Exhausted after final attempt");
                };
                final_alert = Some(alert);
            }
        }

        let alert = final_alert.unwrap();
        assert_eq!(alert.reason, TunFailureReason::ManagedCoreExited);
        assert_eq!(alert.attempts, 3);
        assert_eq!(alert.backoff_seconds, vec![1, 3, 5]);
        assert!(!alert.diagnostics.contains("win-ctrl-secret-123"));
        assert!(!alert.diagnostics.contains("win-sub-456"));
        assert!(!alert.diagnostics.contains("tok-789"));
        assert!(!alert.diagnostics.contains(&data_dir_str));
        assert!(alert.diagnostics.contains("no Kill Switch"));

        let (en_title, en_body) = format_tun_failure_notification("en", &alert);
        let (zh_title, zh_body) = format_tun_failure_notification("zh-CN", &alert);
        for text in [&en_title, &en_body, &zh_title, &zh_body] {
            assert!(!text.is_empty());
            assert!(!text.chars().any(char::is_control));
        }
        assert!(en_body.contains("direct"));
        assert!(zh_body.contains("直连"));

        // Explicit cancel via QuitApplication prevents any scheduled retry from launching.
        backend.begin_tun_recovery(
            TunFailureReason::StateVerificationFailed,
            "verify failed".into(),
            cursor,
        );
        assert!(backend.tun_recovery_active());
        backend
            .execute_profile(AppCommand::QuitApplication)
            .unwrap();
        assert!(!backend.tun_recovery_active());
        assert_eq!(
            backend.poll_at(cursor + Duration::from_secs(30)).unwrap(),
            TunPollAction::None
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn route_conflict_short_circuits_recovery_on_first_attempt_while_ordinary_conflict_retries() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-route-conflict-recovery");
        let t0 = Instant::now();
        backend.tun_session = Some(TunSessionContext {
            settings: NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            },
            baseline: None,
            device: "utun7".into(),
        });
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "helper disconnected".into(),
            t0,
        );

        // Ordinary Conflict errors (such as "Runtime changed") must keep retrying normally.
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        assert_eq!(attempt_index, 0);
        let ordinary_outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation,
                attempt_index,
                engine: None,
                result: Err(AppError::new(ErrorCode::Conflict, "Runtime changed")),
            },
            t0 + TUN_RECOVERY_BACKOFFS[0],
        );
        assert!(matches!(
            ordinary_outcome,
            TunRecoveryOutcome::RetryScheduled
        ));
        assert!(backend.tun_recovery_active());
        assert!(backend.tun_failure_alert.is_none());

        // Dedicated route-conflict error on attempt 1 (index 0) short-circuits immediately with
        // attempts == 1 and backoff_seconds == [1], never reporting 3 attempts.
        backend.cancel_tun_recovery();
        backend.tun_session = Some(TunSessionContext {
            settings: NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            },
            baseline: None,
            device: "utun7".into(),
        });
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "helper disconnected".into(),
            t0,
        );
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        assert_eq!(attempt_index, 0);
        let outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation,
                attempt_index,
                engine: None,
                result: Err(AppError::new(
                    ErrorCode::Conflict,
                    "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1,128.0.0.0/1",
                )),
            },
            t0 + TUN_RECOVERY_BACKOFFS[0],
        );
        let TunRecoveryOutcome::Exhausted { alert, .. } = outcome else {
            panic!("expected Exhausted on dedicated route conflict");
        };
        assert!(!backend.tun_recovery_active());
        assert!(backend.tun_session.is_none());
        assert_eq!(alert.reason, TunFailureReason::RouteConflict);
        assert_eq!(alert.attempts, 1);
        assert_eq!(alert.backoff_seconds, vec![1]);
        assert!(alert.last_error.contains("(utun4)"));
        assert!(!alert.last_error.contains("TUN_ROUTE_CONFLICT:"));
        assert!(!alert.last_error.contains("0.0.0.0/1"));
        assert!(alert.diagnostics.contains("reason: route_conflict"));
        assert!(
            alert
                .diagnostics
                .contains("recovery_attempts: 1 (backoff_seconds: 1)")
        );

        let (_, en_body) = format_tun_failure_notification("en", &alert);
        let (_, zh_body) = format_tun_failure_notification("zh-CN", &alert);
        assert!(en_body.contains("1"));
        assert!(zh_body.contains("1"));

        // Pure CIDR payload falls back to generic localized wording without appending raw CIDR.
        backend.begin_tun_recovery(
            TunFailureReason::HelperDisconnected,
            "helper disconnected".into(),
            t0,
        );
        let (generation, attempt_index, _) = simulate_in_flight_attempt(&mut backend);
        let fallback_outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation,
                attempt_index,
                engine: None,
                result: Err(AppError::new(
                    ErrorCode::Conflict,
                    "TUN_ROUTE_CONFLICT:0.0.0.0/1",
                )),
            },
            t0 + TUN_RECOVERY_BACKOFFS[0],
        );
        let TunRecoveryOutcome::Exhausted {
            alert: fallback_alert,
            ..
        } = fallback_outcome
        else {
            panic!("expected Exhausted for fallback route conflict");
        };
        assert_eq!(fallback_alert.reason, TunFailureReason::RouteConflict);
        assert_eq!(fallback_alert.attempts, 1);
        assert!(!fallback_alert.last_error.contains("0.0.0.0/1"));

        // Stale completion with dedicated route conflict must still be ignored.
        let stale_outcome = backend.finish_tun_recovery_attempt(
            TunRecoveryCompletion {
                generation: generation.wrapping_add(99),
                attempt_index: 0,
                engine: None,
                result: Err(AppError::new(
                    ErrorCode::Conflict,
                    "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1",
                )),
            },
            t0 + TUN_RECOVERY_BACKOFFS[0],
        );
        assert!(matches!(stale_outcome, TunRecoveryOutcome::None));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn manual_tun_enable_localizes_route_conflict_and_preserves_rollback_and_ordinary_conflicts() {
        let (mut backend, dir) = super::super::tests::test_backend("tun-manual-route-conflict");
        let dedicated = AppError::new(
            ErrorCode::Conflict,
            "TUN_ROUTE_CONFLICT:utun4:0.0.0.0/1\nsecret-line",
        );

        let zh_ok = backend.format_manual_tun_enable_error(
            crate::i18n::Lang::ZhCn,
            dedicated.clone(),
            true,
        );
        assert_eq!(zh_ok.code, ErrorCode::Conflict);
        assert_eq!(
            zh_ok.message,
            crate::i18n::tr(crate::i18n::Lang::ZhCn, "tun.error.route_conflict")
        );
        assert!(!zh_ok.message.contains("utun4"));
        assert!(!zh_ok.message.contains("0.0.0.0/1"));

        let zh_incomplete = backend.format_manual_tun_enable_error(
            crate::i18n::Lang::ZhCn,
            dedicated.clone(),
            false,
        );
        assert_eq!(zh_incomplete.code, ErrorCode::Conflict);
        assert_eq!(
            zh_incomplete.message,
            crate::i18n::tr(
                crate::i18n::Lang::ZhCn,
                "tun.error.route_conflict_rollback_incomplete"
            )
        );

        let en_ok =
            backend.format_manual_tun_enable_error(crate::i18n::Lang::En, dedicated.clone(), true);
        assert_eq!(
            en_ok.message,
            crate::i18n::tr(crate::i18n::Lang::En, "tun.error.route_conflict")
        );

        let en_incomplete =
            backend.format_manual_tun_enable_error(crate::i18n::Lang::En, dedicated, false);
        assert_eq!(
            en_incomplete.message,
            crate::i18n::tr(
                crate::i18n::Lang::En,
                "tun.error.route_conflict_rollback_incomplete"
            )
        );

        // Ordinary Conflict must keep its existing error wrapper untouched.
        let ordinary = backend.format_manual_tun_enable_error(
            crate::i18n::Lang::ZhCn,
            AppError::new(ErrorCode::Conflict, "Runtime changed"),
            true,
        );
        assert_eq!(ordinary.code, ErrorCode::Conflict);
        assert_eq!(
            ordinary.message,
            "TUN enable failed: Runtime changed; recovery verified"
        );

        let _ = fs::remove_dir_all(dir);
    }
}
