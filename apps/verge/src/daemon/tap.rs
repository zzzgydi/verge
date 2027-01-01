use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use super::*;
mod diagnosis;
use crate::mcp::state::AuthContext;
use crate::tap::TapDiagnosisStatus;
#[cfg(test)]
use crate::tap::sidecar::tap_data_dir;
use crate::{
    application::{CoreControl as _, RuntimeControl as _},
    tap::{
        TAP_LOCAL_HOST, TapCaptureConfig, TapCommand, TapCommandOutput, TapCoreUpdateResult,
        TapCoreUpdateStatus, TapDiagnosticsCapability, TapLogEntry, TapRuleset,
        TapRuntimeInjection, TapSessionStatus, TapSettingsPatch,
        cert::{ca_cert_path, check_ca_trusted, export_ca_pem, install_and_trust_ca},
        client::TapClient,
        rules::{load_tap_rules_locked, save_tap_rules_locked, sync_tap_config_to_runtime},
        sidecar::{
            TapCoreDownloadOutcome, TapdProcess, allocate_loopback_port, install_tap_core_binary,
            prepare_tap_core_update, record_tap_diagnostics_capability, resolve_tapd_binary,
            tap_config_dir, tap_diagnostics_capability, tap_runtime_dir, tap_version,
        },
    },
};
use diagnosis::Diagnosis;

const CA_TRUST_TTL: Duration = Duration::from_secs(30);

struct CaTrust {
    path: PathBuf,
    modified: SystemTime,
    len: u64,
    checked_at: Instant,
    trusted: Option<bool>,
}

#[derive(Default)]
pub(crate) struct TapManager {
    instance_id: Option<String>,
    diagnosis: Option<Diagnosis>,
    retry_route_cleanup: Option<Instant>,
    process: Option<TapdProcess>,
    client: Option<TapClient>,
    ca_trust: Option<CaTrust>,
    running_binary: Option<PathBuf>,
    running_diagnostics: TapDiagnosticsCapability,
    paused: bool,
    retained_logs: Vec<TapLogEntry>,
    last_error: Option<String>,
    rules_lock: Arc<Mutex<Option<TapClient>>>,
}

fn env_tapd_override() -> Option<PathBuf> {
    std::env::var_os("VERGE_TAPD_PATH")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn config_runtime_eq(a: &TapCaptureConfig, b: &TapCaptureConfig) -> bool {
    a.scope_mode == b.scope_mode
        && a.upstream_mode == b.upstream_mode
        && a.domains == b.domains
        && a.processes == b.processes
        && a.bypass_hosts == b.bypass_hosts
        && a.block_quic == b.block_quic
        && a.storage_mb == b.storage_mb
}

impl TapManager {
    pub(crate) fn reap_if_exited(&mut self) -> bool {
        if let Some(process) = self.process.as_mut()
            && !process.is_alive()
        {
            self.stop();
            self.last_error = Some("verge-tapd exited unexpectedly".into());
            return true;
        }
        false
    }

    pub(crate) fn is_running(&mut self) -> bool {
        self.reap_if_exited();
        self.process.is_some()
    }

    pub(crate) fn is_running_snapshot(&self) -> bool {
        self.process.is_some()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.process.is_some() && self.paused
    }

    pub(crate) fn set_paused(&mut self, paused: bool) {
        self.paused = self.process.is_some() && paused;
    }

    pub(crate) fn binary_available_snapshot(
        &self,
        data_dir: &Path,
        bundled_resources: Option<&Path>,
    ) -> bool {
        self.process.is_some()
            || resolve_tapd_binary(env_tapd_override(), data_dir, bundled_resources).is_some()
    }

    pub(crate) fn api_credentials(&mut self) -> Option<(String, String)> {
        self.reap_if_exited();
        let ready = self.process.as_ref()?.ready();
        Some((ready.api_addr.clone(), ready.ui_token.clone()))
    }

    fn client(&self) -> Result<&TapClient, AppError> {
        self.client
            .as_ref()
            .ok_or_else(|| AppError::new(ErrorCode::Conflict, "MitM capture is not running"))
    }

    pub(crate) fn rules_lock(&self) -> Arc<Mutex<Option<TapClient>>> {
        Arc::clone(&self.rules_lock)
    }

    pub(crate) fn ca_path(&self, data_dir: &Path) -> PathBuf {
        if let Some(process) = &self.process {
            let path = &process.ready().ca_cert_path;
            if !path.is_empty() {
                return PathBuf::from(path);
            }
        }
        ca_cert_path(data_dir)
    }

    fn ca_trusted(
        &mut self,
        path: &Path,
        verify: impl FnOnce(&Path) -> Option<bool>,
    ) -> Option<bool> {
        let Ok(metadata) = path.metadata() else {
            self.ca_trust = None;
            return None;
        };
        let Ok(modified) = metadata.modified() else {
            self.ca_trust = None;
            return verify(path);
        };
        if let Some(entry) = &self.ca_trust
            && entry.path == path
            && entry.modified == modified
            && entry.len == metadata.len()
            && entry.checked_at.elapsed() < CA_TRUST_TTL
        {
            return entry.trusted;
        }
        let trusted = verify(path);
        self.ca_trust = Some(CaTrust {
            path: path.to_owned(),
            modified,
            len: metadata.len(),
            checked_at: Instant::now(),
            trusted,
        });
        trusted
    }

    pub(crate) fn status(
        &mut self,
        data_dir: &Path,
        bundled_resources: Option<&Path>,
        config: &TapCaptureConfig,
    ) -> TapSessionStatus {
        self.reap_if_exited();
        let binary = resolve_tapd_binary(env_tapd_override(), data_dir, bundled_resources);
        let ca_path = self.ca_path(data_dir);
        let ca_trusted = self.ca_trusted(&ca_path, check_ca_trusted);
        let probed_version = binary.as_deref().and_then(tap_version);
        let diagnostics_capability = if self.process.is_some() {
            self.running_diagnostics
        } else {
            binary
                .as_deref()
                .map(tap_diagnostics_capability)
                .unwrap_or_default()
        };
        if let Some(process) = &self.process {
            let ready = process.ready();
            TapSessionStatus {
                instance_id: self.instance(),
                diagnosis: self.diagnosis_status(),
                running: true,
                paused: self.paused,
                binary_available: true,
                binary_path: self
                    .running_binary
                    .as_ref()
                    .or(binary.as_ref())
                    .map(|path| path.display().to_string()),
                proxy_addr: Some(ready.proxy_addr.clone()),
                api_addr: Some(ready.api_addr.clone()),
                return_port: Some(process.return_port()),
                ui_token: Some(ready.ui_token.clone()),
                ca_cert_path: Some(ca_path.display().to_string()),
                ca_trusted,
                cert_download_url: Some(format!("http://{TAP_LOCAL_HOST}/ca.crt")),
                version: (!ready.version.is_empty())
                    .then(|| ready.version.clone())
                    .or(probed_version),
                diagnostics_capability,
                pid: Some(ready.pid),
                last_error: self.last_error.clone(),
                config: config.clone(),
                temporary_config: None,
            }
        } else {
            TapSessionStatus {
                instance_id: None,
                diagnosis: None,
                running: false,
                paused: false,
                binary_available: binary.is_some(),
                binary_path: binary.map(|path| path.display().to_string()),
                proxy_addr: None,
                api_addr: None,
                return_port: None,
                ui_token: None,
                ca_cert_path: ca_path.is_file().then(|| ca_path.display().to_string()),
                ca_trusted,
                cert_download_url: None,
                version: probed_version,
                diagnostics_capability,
                pid: None,
                last_error: self.last_error.clone(),
                config: config.clone(),
                temporary_config: None,
            }
        }
    }

    #[cfg(test)]
    fn set_process_locked(&mut self, live_client: &mut Option<TapClient>, process: TapdProcess) {
        let ready = process.ready();
        let client = TapClient::new(&ready.api_addr, &ready.ui_token).unwrap();
        self.register_process_locked(live_client, process, client);
    }

    fn register_process_locked(
        &mut self,
        live_client: &mut Option<TapClient>,
        process: TapdProcess,
        client: TapClient,
    ) {
        self.stop_unlocked();
        // Both handles share the HTTP pool initialized for this process's ready credentials.
        *live_client = Some(client.clone());
        self.client = Some(client);
        self.retained_logs.clear();
        self.process = Some(process);
        self.last_error = None;
    }

    pub(crate) fn set_last_error(&mut self, error: Option<String>) {
        self.last_error = error;
    }

    fn logs(&self) -> Vec<TapLogEntry> {
        if let Some(process) = &self.process {
            process.logs()
        } else {
            self.retained_logs.clone()
        }
    }

    pub(crate) fn clear_logs(&mut self) {
        self.reap_if_exited();
        if let Some(process) = &self.process {
            process.clear_logs();
        }
        self.retained_logs.clear();
    }

    fn stop_unlocked(&mut self) {
        self.client = None;
        self.ca_trust = None;
        self.instance_id = None;
        self.diagnosis = None;
        self.running_binary = None;
        self.running_diagnostics = TapDiagnosticsCapability::Unknown;
        self.paused = false;
        if let Some(mut process) = self.process.take() {
            process.stop();
            self.retained_logs = process.logs();
        }
    }

    pub(crate) fn stop(&mut self) {
        let rules_lock = Arc::clone(&self.rules_lock);
        let mut live_client = rules_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *live_client = None;
        self.stop_unlocked();
    }

    pub(crate) fn shutdown(&mut self) {
        self.stop();
    }
}

#[derive(Clone)]
pub(super) struct TapRulesHandle {
    tap_config_dir: PathBuf,
    live_client: Arc<Mutex<Option<TapClient>>>,
}

impl TapRulesHandle {
    pub(super) fn get_rules(&self) -> Result<TapRuleset, AppError> {
        self.with_locked_rules(load_tap_rules_locked)
    }

    pub(super) fn update_rules(&self, ruleset: &TapRuleset) -> Result<TapRuleset, AppError> {
        self.with_locked_rules(|tap_config_dir, live_ref| {
            save_tap_rules_locked(tap_config_dir, live_ref, ruleset)
        })
    }

    pub(super) fn with_locked_rules<T>(
        &self,
        f: impl FnOnce(&Path, Option<&TapClient>) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let guard = self
            .live_client
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        f(&self.tap_config_dir, guard.as_ref())
    }
}

impl Backend {
    /// Both the GUI and MCP read only the bounded, sanitized sidecar log window.
    pub(super) fn redacted_tap_logs(&self) -> Vec<TapLogEntry> {
        let mut logs = self.tap.logs();
        let sensitive = self.sensitive_values();
        let refs: Vec<_> = sensitive.iter().map(String::as_str).collect();
        for entry in &mut logs {
            // Sidecar stderr can include free-form HTTP headers. Do not try to parse
            // and partially expose a credential-bearing line.
            let lower = entry.payload.to_ascii_lowercase();
            if [
                "authorization:",
                "cookie:",
                "x-api-key:",
                "bearer ",
                "password=",
                "token=",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                entry.payload = "[REDACTED]".into();
            } else if let std::borrow::Cow::Owned(clean) = crate::application::redact_sensitive_text(
                &entry.payload,
                &self.config.secret,
                &refs,
            ) {
                entry.payload = clean;
            }
        }
        logs
    }

    pub(super) fn reap_tap_if_exited(&mut self) {
        let expired = self
            .tap
            .diagnosis
            .as_ref()
            .is_some_and(|d| d.expired(Instant::now()));
        if expired
            && let Some(client) = self.tap.client.as_ref()
            && let Err(error) = client.patch_settings(&TapSettingsPatch {
                bypass_hosts: None,
                paused: Some(true),
                storage_mb: None,
            })
        {
            self.log_app(
                "warning",
                format!("Failed to pause expired capture: {}", error.message),
            );
            self.tap.stop();
        }
        let exited = self.tap.reap_if_exited()
            || (!self.tap.is_running_snapshot() && self.profiles.tap_injection().is_some());
        let retry = self
            .tap
            .retry_route_cleanup
            .is_some_and(|at| Instant::now() >= at);
        if !expired && !exited && !retry {
            return;
        }

        self.profiles.set_tap_injection(None);
        self.tap.retry_route_cleanup = None;
        // Recovery stopped the core and will use the updated injection on retry.
        if !self.tun_recovery_active()
            && self.engine.is_some()
            && self.profiles.selected().is_some()
            && let Err(error) = self.reload_mihomo_for_tap()
        {
            // The running engine can still have the old rule even though the
            // in-memory injection has gone. Retry against the latest profile.
            self.tap.retry_route_cleanup = Some(Instant::now() + Duration::from_secs(5));
            let message = format!(
                "Failed to remove MitM routing, retrying in 5s: {}",
                error.message
            );
            self.tap.set_last_error(Some(message.clone()));
            if !retry {
                self.log_app("warning", message);
            }
        }
        if expired {
            self.tap.stop();
            self.log_app("info", "Temporary MitM capture expired");
        } else if exited {
            self.log_app("error", "verge-tapd exited unexpectedly");
        } else if self.tap.retry_route_cleanup.is_none() {
            self.tap.set_last_error(None);
            self.log_app("info", "Removed stale MitM routing");
        }
    }

    pub(super) fn tap_status(&mut self) -> TapSessionStatus {
        self.reap_tap_if_exited();
        let bundled = bundled_resources_directory();
        let mut status = self.tap.status(
            &self.config.data_dir,
            bundled.as_deref(),
            &self.settings.get().tap,
        );
        if status.diagnosis.is_some() {
            status.temporary_config = self
                .profiles
                .tap_injection()
                .map(|runtime| Box::new(runtime.config.clone()));
        }
        status
    }

    pub(super) fn shutdown_tap(&mut self) {
        self.profiles.set_tap_injection(None);
        self.tap.shutdown();
    }

    pub(super) fn execute_tap(
        &mut self,
        command: TapCommand,
    ) -> Result<TapCommandOutput, AppError> {
        let stop_instance = matches!(command, TapCommand::StopInstance { .. });
        match command {
            TapCommand::TakeOver { instance_id } | TapCommand::StopInstance { instance_id } => {
                self.reap_tap_if_exited();
                if self.tap.instance_id.as_ref() != Some(&instance_id) {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "MitM capture instance changed",
                    ));
                }
                if stop_instance {
                    return self
                        .stop_tap()
                        .map(|status| TapCommandOutput::Status(Box::new(status)));
                }
                self.tap.take_over()?;
                Ok(TapCommandOutput::Status(Box::new(self.tap_status())))
            }
            TapCommand::GetStatus => Ok(TapCommandOutput::Status(Box::new(self.tap_status()))),
            TapCommand::GetLogs => {
                self.reap_tap_if_exited();
                Ok(TapCommandOutput::Logs(self.redacted_tap_logs()))
            }
            TapCommand::ClearLogs => {
                self.reap_tap_if_exited();
                self.tap.clear_logs();
                Ok(TapCommandOutput::Logs(Vec::new()))
            }
            TapCommand::GetRules => self.get_tap_rules().map(TapCommandOutput::Rules),
            TapCommand::UpdateRules { ruleset } => {
                self.update_tap_rules(ruleset).map(TapCommandOutput::Rules)
            }
            TapCommand::Start { config } => self
                .start_tap(config)
                .map(|status| TapCommandOutput::Status(Box::new(status))),
            TapCommand::Stop => self
                .stop_tap()
                .map(|status| TapCommandOutput::Status(Box::new(status))),
            TapCommand::SetPaused { paused } => self
                .set_tap_paused(paused)
                .map(|status| TapCommandOutput::Status(Box::new(status))),
            TapCommand::UpdateConfig { config } => self
                .update_tap_config(config)
                .map(|status| TapCommandOutput::Status(Box::new(status))),
            TapCommand::InstallCaCert => self
                .install_tap_ca_cert()
                .map(|status| TapCommandOutput::Status(Box::new(status))),
            TapCommand::ExportCaCert { destination } => self.export_tap_ca_cert(&destination),
            TapCommand::UpdateCore { version } => self
                .update_tap_core(&version)
                .map(TapCommandOutput::CoreUpdate),
        }
    }

    fn persist_tap_config(
        &mut self,
        config: &TapCaptureConfig,
    ) -> Result<TapCaptureConfig, AppError> {
        let normalized = config.normalized();
        normalized.validate()?;
        let mut settings = self.settings.get().clone();
        settings.tap = normalized.clone();
        self.persist_settings(&settings)?;
        Ok(normalized)
    }

    pub(super) fn start_tap(
        &mut self,
        config: TapCaptureConfig,
    ) -> Result<TapSessionStatus, AppError> {
        self.start_tap_inner(config, true)
    }

    fn start_tap_inner(
        &mut self,
        config: TapCaptureConfig,
        allow_clear_on_start: bool,
    ) -> Result<TapSessionStatus, AppError> {
        self.ensure_tun_recovery_idle()?;
        self.reap_tap_if_exited();
        self.tap.require_regular()?;
        let config = self.persist_tap_config(&config)?;
        self.launch_tap(config, allow_clear_on_start, None)
    }
    fn launch_tap(
        &mut self,
        config: TapCaptureConfig,
        allow_clear_on_start: bool,
        diagnosis: Option<Diagnosis>,
    ) -> Result<TapSessionStatus, AppError> {
        let temporary = diagnosis.is_some();
        if self.tap.is_running() {
            if self
                .profiles
                .tap_injection()
                .is_none_or(|current| current.config != config)
            {
                self.apply_tap_config_to_running(&config)?;
            }
            return Ok(self.tap_status());
        }
        if self.engine.is_none() {
            return Err(self.runtime_unavailable());
        }
        if self.profiles.selected().is_none() {
            return Err(AppError::new(
                ErrorCode::NotFound,
                "Select a profile before starting MitM capture",
            ));
        }
        if let Some(engine) = self.engine.as_mut()
            && matches!(engine.runtime.mode(), Ok(crate::domain::RunMode::Global))
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "MitM capture requires Rule mode; switch out of Global mode before starting capture",
            ));
        }

        let bundled = bundled_resources_directory();
        let binary = resolve_tapd_binary(
            env_tapd_override(),
            &self.config.data_dir,
            bundled.as_deref(),
        )
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, "verge-tapd binary not found"))?;
        let return_port = allocate_loopback_port()?;
        let runtime_dir = tap_runtime_dir(&self.config.data_dir);
        // Serialize sidecar startup (`config/tap/` -> `runtime/tap/` sync and `rules.json`
        // read through live process registration) against offline rule reads/writes and
        // MCP undo operations.
        let rules_lock = self.tap.rules_lock();
        let mut live_client = rules_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !temporary && let Err(error) = sync_tap_config_to_runtime(&self.config.data_dir) {
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }
        let instance_id = generate_secret()?;
        // The sidecar may generate a new CA even if startup subsequently fails.
        self.tap.ca_trust = None;
        let mut process = if temporary {
            TapdProcess::spawn_with_mode(&binary, &runtime_dir, return_port, &config, true)?
        } else {
            TapdProcess::spawn(&binary, &runtime_dir, return_port, &config)?
        };

        let client = {
            let ready = process.ready();
            TapClient::new(ready.api_addr.clone(), ready.ui_token.clone())
        };
        let client = match client {
            Ok(client) => client,
            Err(error) => {
                process.stop();
                self.tap.set_last_error(Some(error.message.clone()));
                return Err(error);
            }
        };
        let status_probe = client.status();
        let observed_capability = match &status_probe {
            Ok(status) => record_tap_diagnostics_capability(&binary, status.diagnostics),
            Err(error) => {
                if !temporary {
                    eprintln!("Failed to verify verge-tapd diagnostics ({:?})", error.code);
                }
                TapDiagnosticsCapability::Unknown
            }
        };
        if temporary
            && let Err(error) = status_probe.and_then(|status| {
                if status.temporary_capture && status.diagnostics && status.capture_count == 0 {
                    Ok(())
                } else if !status.diagnostics {
                    Err(AppError::new(
                        ErrorCode::CoreUnavailable,
                        "Update verge-tapd: on-demand diagnostics, sanitized pagination, and event waiting require a newer verge-tapd",
                    ))
                } else {
                    Err(AppError::new(
                        ErrorCode::CoreUnavailable,
                        "A diagnostics-enabled isolated verge-tapd is required",
                    ))
                }
            })
        {
            process.stop();
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }
        let should_clear_on_start = allow_clear_on_start && config.clear_on_start;
        if let Err(error) = client.patch_settings(&TapSettingsPatch {
            bypass_hosts: Some(config.bypass_hosts.clone()),
            paused: should_clear_on_start.then_some(true),
            storage_mb: Some(config.storage_mb),
        }) {
            process.stop();
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }

        let injection = TapRuntimeInjection {
            diagnostic_intersection: temporary,
            tap_proxy_port: process.proxy_port(),
            return_port,
            config: config.clone(),
        };
        self.profiles.set_tap_injection(Some(injection));
        if let Err(error) = self.reload_mihomo_for_tap() {
            self.profiles.set_tap_injection(None);
            process.stop();
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }

        // Clear previous persisted flows only after Mihomo reload succeeds so a failed start
        // never erases existing history; verge-tapd was started paused above so no new-session
        // flows are captured and wiped before unpausing.
        if should_clear_on_start {
            if let Err(error) = client.clear_flows() {
                self.log_app(
                    "warning",
                    format!(
                        "Failed to clear previous MitM flows on capture start: {}",
                        error.message
                    ),
                );
            }
            if let Err(error) = client.patch_settings(&TapSettingsPatch {
                bypass_hosts: None,
                paused: Some(false),
                storage_mb: None,
            }) {
                self.profiles.set_tap_injection(None);
                let _ = self.reload_mihomo_for_tap();
                process.stop();
                self.tap.set_last_error(Some(error.message.clone()));
                return Err(error);
            }
        }

        let proxy_addr = process.ready().proxy_addr.clone();
        self.tap
            .register_process_locked(&mut live_client, process, client);
        self.tap.running_binary = Some(binary);
        self.tap.running_diagnostics = observed_capability;
        self.tap.retry_route_cleanup = None;
        self.tap.instance_id = Some(instance_id);
        self.tap.diagnosis = diagnosis.map(|lease| lease.activated(Instant::now()));
        if temporary {
            // Keep normal rules edits on disk, separate from the temporary rules store.
            *live_client = None;
        }
        drop(live_client);
        self.log_app(
            "info",
            format!("Started MitM capture sidecar on {proxy_addr} (return_port={return_port})"),
        );
        Ok(self.tap_status())
    }

    pub(super) fn stop_tap(&mut self) -> Result<TapSessionStatus, AppError> {
        self.reap_tap_if_exited();
        let previous_injection = self.profiles.tap_injection().cloned();
        self.profiles.set_tap_injection(None);
        if !self.tun_recovery_active()
            && self.engine.is_some()
            && self.profiles.selected().is_some()
            && let Err(error) = self.reload_mihomo_for_tap()
        {
            self.profiles.set_tap_injection(previous_injection);
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }
        self.tap.stop();
        self.tap.retry_route_cleanup = None;
        self.tap.set_last_error(None);
        self.log_app("info", "Stopped MitM capture sidecar");
        Ok(self.tap_status())
    }

    pub(super) fn update_tap_config(
        &mut self,
        config: TapCaptureConfig,
    ) -> Result<TapSessionStatus, AppError> {
        self.reap_tap_if_exited();
        if self.tap.diagnosis.is_some() {
            // Preferences belong to the next regular capture. Do not change the live scope.
            self.persist_tap_config(&config)?;
            return Ok(self.tap_status());
        }
        if self.tap.is_running_snapshot() {
            self.ensure_tun_recovery_idle()?;
        }
        let previous_config = self.settings.get().tap.clone();
        let config = self.persist_tap_config(&config)?;
        self.reap_tap_if_exited();
        if self.tap.is_running()
            && let Err(error) = self.apply_tap_config_to_running(&config)
        {
            let _ = self.persist_tap_config(&previous_config);
            return Err(error);
        }
        Ok(self.tap_status())
    }

    fn apply_tap_config_to_running(&mut self, config: &TapCaptureConfig) -> Result<(), AppError> {
        self.tap.reap_if_exited();
        let Some(process) = self.tap.process.as_ref() else {
            return Ok(());
        };
        let tap_proxy_port = process.proxy_port();
        let return_port = process.return_port();
        let previous_injection = self.profiles.tap_injection().cloned();
        let next_injection = TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port,
            return_port,
            config: config.clone(),
        };
        // `clear_on_start` only takes effect on the next fresh capture start; avoid reloading
        // Mihomo or patching verge-tapd when no runtime-effective capture settings changed.
        if previous_injection.as_ref().is_some_and(|prev| {
            prev.tap_proxy_port == tap_proxy_port
                && prev.return_port == return_port
                && config_runtime_eq(&prev.config, config)
        }) {
            self.profiles.set_tap_injection(Some(next_injection));
            self.tap.set_last_error(None);
            return Ok(());
        }
        self.profiles.set_tap_injection(Some(next_injection));
        if self.engine.is_some()
            && self.profiles.selected().is_some()
            && let Err(error) = self.reload_mihomo_for_tap()
        {
            self.profiles.set_tap_injection(previous_injection);
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }
        let patch_result = self.tap.client().and_then(|client| {
            client.patch_settings(&TapSettingsPatch {
                bypass_hosts: Some(config.bypass_hosts.clone()),
                paused: None,
                storage_mb: Some(config.storage_mb),
            })
        });
        if let Err(error) = patch_result {
            self.profiles.set_tap_injection(previous_injection);
            if self.engine.is_some() && self.profiles.selected().is_some() {
                let _ = self.reload_mihomo_for_tap();
            }
            self.tap.set_last_error(Some(error.message.clone()));
            return Err(error);
        }
        self.tap.set_last_error(None);
        Ok(())
    }

    fn install_tap_ca_cert(&mut self) -> Result<TapSessionStatus, AppError> {
        self.reap_tap_if_exited();
        let cert_path = self.tap.ca_path(&self.config.data_dir);
        self.tap.ca_trust = None;
        install_and_trust_ca(&cert_path)?;
        self.tap.set_last_error(None);
        Ok(self.tap_status())
    }

    pub(super) fn tap_rules_handle(&mut self) -> TapRulesHandle {
        self.reap_tap_if_exited();
        TapRulesHandle {
            tap_config_dir: tap_config_dir(&self.config.data_dir),
            live_client: self.tap.rules_lock(),
        }
    }

    pub(super) fn get_tap_rules(&mut self) -> Result<TapRuleset, AppError> {
        self.reap_tap_if_exited();
        self.tap_rules_handle().get_rules()
    }

    pub(super) fn update_tap_rules(&mut self, ruleset: TapRuleset) -> Result<TapRuleset, AppError> {
        self.reap_tap_if_exited();
        self.tap_rules_handle().update_rules(&ruleset)
    }

    fn export_tap_ca_cert(&mut self, destination: &str) -> Result<TapCommandOutput, AppError> {
        self.reap_tap_if_exited();
        let trimmed = destination.trim();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "export destination must be non-empty",
            ));
        }
        let cert_path = self.tap.ca_path(&self.config.data_dir);
        self.tap.ca_trust = None;
        let exported = export_ca_pem(&cert_path, Path::new(trimmed))?;
        Ok(TapCommandOutput::Exported {
            path: exported.display().to_string(),
        })
    }

    pub(super) fn set_tap_paused(&mut self, paused: bool) -> Result<TapSessionStatus, AppError> {
        self.reap_tap_if_exited();
        self.tap.client()?.patch_settings(&TapSettingsPatch {
            bypass_hosts: None,
            paused: Some(paused),
            storage_mb: None,
        })?;
        self.tap.set_paused(paused);
        self.tap.set_last_error(None);
        Ok(self.tap_status())
    }

    pub(super) fn update_tap_core(
        &mut self,
        version: &str,
    ) -> Result<TapCoreUpdateResult, AppError> {
        self.reap_tap_if_exited();
        self.tap.require_regular()?;
        let current_status = self.tap_status();
        let outcome = prepare_tap_core_update(
            &self.config.data_dir,
            current_status.version.as_deref(),
            Some(version),
        )?;
        self.apply_tap_update(outcome)
    }

    pub(super) fn apply_tap_update(
        &mut self,
        outcome: TapCoreDownloadOutcome,
    ) -> Result<TapCoreUpdateResult, AppError> {
        let current_status = self.tap_status();
        if let Err(error) = self.tap.require_regular() {
            if let TapCoreDownloadOutcome::Downloaded { staging_dir, .. } = &outcome {
                let _ = fs::remove_dir_all(staging_dir);
            }
            return Err(error);
        }
        match outcome {
            TapCoreDownloadOutcome::NoReleasePublished => Ok(TapCoreUpdateResult {
                status: TapCoreUpdateStatus::NoReleasePublished,
                installed_version: current_status.version.clone(),
                latest_version: None,
                binary_path: current_status.binary_path.clone(),
                message: None,
                session: Some(Box::new(current_status)),
            }),
            TapCoreDownloadOutcome::AlreadyUpToDate {
                current_version,
                latest_version,
            } => Ok(TapCoreUpdateResult {
                status: TapCoreUpdateStatus::AlreadyUpToDate,
                installed_version: current_version.or_else(|| current_status.version.clone()),
                latest_version: Some(latest_version),
                binary_path: current_status.binary_path.clone(),
                message: None,
                session: Some(Box::new(current_status)),
            }),
            TapCoreDownloadOutcome::Downloaded {
                latest_version,
                staged_binary,
                staging_dir,
            } => {
                let was_running = self.tap.is_running();
                let was_paused = self.tap.is_paused();
                let saved_config = self.settings.get().tap.clone();
                if was_running
                    && let Err(error) = self
                        .ensure_tun_recovery_idle()
                        .and_then(|_| self.stop_tap())
                {
                    let _ = fs::remove_dir_all(&staging_dir);
                    return Err(error);
                }
                let install_result = install_tap_core_binary(&staged_binary, &self.config.data_dir);
                let _ = fs::remove_dir_all(&staging_dir);
                let installed_path = match install_result {
                    Ok(path) => path,
                    Err(error) => {
                        if was_running {
                            let _ = self.start_tap_inner(saved_config, false);
                        }
                        self.tap.set_last_error(Some(error.message.clone()));
                        return Err(error);
                    }
                };
                if was_running {
                    match self.start_tap_inner(saved_config, false) {
                        Ok(_) => {
                            if was_paused {
                                let _ = self.set_tap_paused(true);
                            }
                        }
                        Err(error) => {
                            self.log_app(
                                "warning",
                                format!(
                                    "Updated verge-tapd but failed to restart MitM capture: {}",
                                    error.message
                                ),
                            );
                        }
                    }
                }
                let session = self.tap_status();
                let installed_version = session
                    .version
                    .clone()
                    .or_else(|| tap_version(&installed_path))
                    .or_else(|| Some(latest_version.clone()));
                self.log_app(
                    "info",
                    format!(
                        "Updated verge-tapd to {} at {}",
                        latest_version,
                        installed_path.display()
                    ),
                );
                Ok(TapCoreUpdateResult {
                    status: TapCoreUpdateStatus::Updated,
                    installed_version,
                    latest_version: Some(latest_version),
                    binary_path: Some(installed_path.display().to_string()),
                    message: None,
                    session: Some(Box::new(session)),
                })
            }
        }
    }

    fn reload_mihomo_for_tap(&mut self) -> Result<(), AppError> {
        self.ensure_tun_recovery_idle()?;
        let selected = self
            .profiles
            .selected()
            .cloned()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Select a profile first"))?;
        if self.engine.is_none() {
            return Err(self.runtime_unavailable());
        }
        if self.tun_lease.is_none() {
            let live_tun = self
                .engine
                .as_mut()
                .and_then(|engine| engine.runtime.network_settings().ok())
                .map(|settings| settings.tun_enabled);
            if let Some(tun_enabled) = live_tun {
                self.profiles.preserve_runtime_tun(tun_enabled);
            }
        }
        let baseline = self.engine.as_mut().and_then(|engine| {
            let mode = engine.runtime.mode().ok()?;
            let snapshot = engine.runtime.proxy_groups().ok()?;
            let selections: Vec<(String, String)> = snapshot
                .groups
                .into_iter()
                .filter(|group| group.kind.eq_ignore_ascii_case("selector"))
                .filter_map(|group| group.selected.map(|node| (group.name, node)))
                .collect();
            Some((mode, selections))
        });

        let yaml = self.profiles.yaml(&selected)?;
        let candidate = self.profiles.prepare_runtime_candidate(
            &selected,
            &yaml,
            self.config.controller,
            &self.config.secret,
        )?;
        {
            let engine = self.engine.as_mut().expect("engine checked above");
            let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
            core.validate_candidate(candidate.path())?;
        }

        let previous = self.profiles.snapshot_runtime_artifact()?;
        let runtime_path = self.profiles.commit_runtime_candidate(candidate)?;
        let applied = {
            let engine = self.engine.as_mut().expect("engine checked above");
            let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
            core.apply_config(&runtime_path)
                .and_then(|()| core.health())
        }
        .and_then(|()| self.synchronize_owned_proxy());
        if let Err(error) = applied {
            if let Ok(Some(restored_path)) =
                self.profiles.restore_runtime_snapshot(previous.as_deref())
                && let Some(engine) = self.engine.as_mut()
            {
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                let _ = core.apply_config(&restored_path);
                if let Some((mode, selections)) = baseline {
                    let _ = engine.runtime.set_mode(mode);
                    for (group, node) in selections {
                        let _ = engine.runtime.select_proxy(&group, &node);
                    }
                }
            }
            return Err(error);
        }
        if let (Some(engine), Some((mode, selections))) = (&mut self.engine, baseline) {
            let _ = engine.runtime.set_mode(mode);
            for (group, node) in selections {
                let _ = engine.runtime.select_proxy(&group, &node);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::LogSource;

    #[test]
    fn ca_trust_cache_expires_and_tracks_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ca.pem");
        let mut tap = TapManager::default();
        std::fs::write(&path, "first").unwrap();
        assert_eq!(tap.ca_trusted(&path, |_| Some(true)), Some(true));
        assert_eq!(
            tap.ca_trusted(&path, |_| panic!("unexpected verification")),
            Some(true)
        );

        tap.ca_trust.as_mut().unwrap().checked_at -= CA_TRUST_TTL;
        assert_eq!(tap.ca_trusted(&path, |_| Some(false)), Some(false));
        std::fs::write(&path, "replacement").unwrap();
        assert_eq!(tap.ca_trusted(&path, |_| Some(true)), Some(true));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(tap.ca_trusted(&path, |_| panic!("missing CA")), None);
        assert!(tap.ca_trust.is_none());
    }

    #[test]
    fn stopped_tap_logs_are_explicit_filtered_and_redacted() {
        let (mut backend, dir) = super::super::tests::test_backend("tap-log-source");
        backend.tap.retained_logs = vec![
            TapLogEntry {
                level: "warning".into(),
                payload: "Cookie: session=fixture".into(),
            },
            TapLogEntry {
                level: "error".into(),
                payload: format!("connection failed {}", backend.config.secret),
            },
            TapLogEntry {
                level: "info".into(),
                payload: "last line".into(),
            },
        ];
        let logs = backend
            .recent_logs(Some(LogSource::Tap), Some("warning"), 2)
            .unwrap();
        assert_eq!(logs.len(), 2);
        assert!(logs.iter().all(|v| v.source == LogSource::Tap));
        assert_eq!(logs[0].payload, "[REDACTED]");
        assert!(logs[1].payload.contains("[REDACTED_SECRET]"));
        assert_eq!(backend.redacted_tap_logs()[1].payload, logs[1].payload);
        assert_eq!(
            backend
                .recent_logs(Some(LogSource::Tap), Some("warning"), 1)
                .unwrap(),
            logs[1..]
        );
        assert!(
            backend
                .recent_logs(None, None, 500)
                .unwrap()
                .iter()
                .all(|v| v.source != LogSource::Tap)
        );
        assert!(
            backend
                .recent_logs(Some(LogSource::Tap), None, 501)
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
