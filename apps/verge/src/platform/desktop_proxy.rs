//! Windows and Linux system proxy management with lossless per-protocol
//! snapshots, atomic recovery records, post-write readback verification,
//! and rollback on partial failure.
//!
//! - Windows: reads/writes WinINet `INTERNET_OPTION_PER_CONNECTION_OPTION`
//!   (flags including `PROXY_TYPE_AUTO_DETECT`, proxy server, bypass list, and
//!   PAC URL) in a single atomic call, avoiding stale `AutoConfigURL` false
//!   positives and formatting IPv6 hosts as `[host]:port`.
//! - Linux: drives GNOME (`gsettings`) or KDE (`kreadconfig`/`kwriteconfig`)
//!   strictly within the active desktop's own backend without clobbering
//!   un-snapshotted foreign backends, with strict exit-status checks, lossless
//!   per-protocol `http`/`https`/`socks` snapshots, unsupported mode refusal,
//!   and valid GVariant empty arrays (`[]`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::domain::{
    AppError, AutoProxyState, ProxyEndpoint, ProxyProtocolState, SystemProxyServiceState,
    SystemProxyState, SystemProxyTarget,
};

use super::{
    SystemProxyPlatform, platform_error, remove_recovery, validate_argument, validate_services,
};

pub const DEFAULT_DESKTOP_SERVICE: &str = "Default";

/// Platform service state paired with Windows-specific `PROXY_TYPE_AUTO_DETECT`
/// (WPAD) so WinINet flags round-trip losslessly across enable/disable/recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesktopServiceSnapshot {
    pub service: SystemProxyServiceState,
    pub auto_detect: Option<bool>,
    /// Originating Linux desktop proxy backend (`"gnome"` or `"kde"`) so
    /// crash recovery restores into the exact backend that was snapshotted.
    pub linux_backend: Option<String>,
}

/// Process-scoped ownership token shared by all `DesktopSystemProxy` handles
/// inside one daemon process so crash/logoff recovery only touches records owned
/// by that exact daemon instance.
pub(crate) fn process_proxy_owner_id() -> &'static str {
    static OWNER_ID: OnceLock<String> = OnceLock::new();
    OWNER_ID.get_or_init(|| {
        let mut nonce = [0u8; 8];
        let _ = getrandom::fill(&mut nonce);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{stamp}-{}", std::process::id(), hex::encode(nonce))
    })
}

/// Outcome of an ownership-guarded desktop system proxy recovery attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedRecoveryOutcome {
    /// No pending recovery record was present on disk.
    NoPendingRecord,
    /// The pending record belongs to a different Verge daemon instance; left untouched.
    OwnedByAnotherInstance,
    /// Live OS proxy still matched this instance's applied target; restored original settings.
    Restored(SystemProxyState),
    /// User or another app replaced the OS proxy; kept the user's settings and removed stale record.
    SkippedUserModified(SystemProxyState),
}

/// Backward-compatible recovery file schema that preserves `SystemProxyState`
/// plus optional Windows `PROXY_TYPE_AUTO_DETECT`, Linux backend affinity, and
/// instance ownership metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DesktopRecoveryRecord {
    #[serde(flatten)]
    state: SystemProxyState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    windows_auto_detect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    linux_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applied_target: Option<SystemProxyTarget>,
}

fn write_desktop_recovery(path: &Path, record: &DesktopRecoveryRecord) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| platform_error(format!("failed to create recovery dir: {error}")))?;
    }
    let payload = serde_json::to_vec_pretty(record)
        .map_err(|error| platform_error(format!("failed to encode proxy recovery: {error}")))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &payload)
        .map_err(|error| platform_error(format!("failed to write proxy recovery: {error}")))?;
    super::atomic_replace_file(&tmp, path)
        .map_err(|error| platform_error(format!("failed to commit proxy recovery: {error}")))?;
    Ok(())
}

fn read_desktop_recovery(path: &Path) -> Result<DesktopRecoveryRecord, AppError> {
    if !path.is_file() {
        return Err(AppError::new(
            crate::domain::ErrorCode::NotFound,
            "no pending system proxy recovery record",
        ));
    }
    let bytes = fs::read(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AppError::new(
                crate::domain::ErrorCode::NotFound,
                "no pending system proxy recovery record",
            )
        } else {
            platform_error(format!("failed to read proxy recovery: {error}"))
        }
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|error| platform_error(format!("failed to decode proxy recovery: {error}")))
}

/// Narrow abstraction over the native Windows/Linux proxy store so all
/// snapshot, recovery, rollback, verification, and formatting logic can be
/// unit-tested deterministically on every host OS.
pub(crate) trait DesktopProxyBackend {
    fn read_service(
        &mut self,
        service: &str,
        linux_backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError>;
    fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError>;
}

/// Native Windows/Linux backend.
#[cfg(not(target_os = "macos"))]
#[derive(Default)]
pub struct NativeDesktopProxyBackend;

#[cfg(target_os = "windows")]
impl DesktopProxyBackend for NativeDesktopProxyBackend {
    fn read_service(
        &mut self,
        service: &str,
        _linux_backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        windows_native::read_wininet_proxy(service)
    }

    fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
        windows_native::write_wininet_proxy(snapshot)
    }
}

#[cfg(target_os = "linux")]
impl DesktopProxyBackend for NativeDesktopProxyBackend {
    fn read_service(
        &mut self,
        service: &str,
        linux_backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        linux_native::read_linux_proxy(service, linux_backend_hint)
    }

    fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
        linux_native::write_linux_proxy(&snapshot.service, snapshot.linux_backend.as_deref())
    }
}

#[cfg(all(
    not(target_os = "macos"),
    not(target_os = "windows"),
    not(target_os = "linux")
))]
impl DesktopProxyBackend for NativeDesktopProxyBackend {
    fn read_service(
        &mut self,
        service: &str,
        _linux_backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        Ok(DesktopServiceSnapshot {
            service: empty_service_state(service),
            auto_detect: None,
            linux_backend: None,
        })
    }

    fn write_service(&mut self, _snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
        Err(platform_error(
            "system proxy management is not supported on this platform",
        ))
    }
}

pub(crate) struct DesktopSystemProxy<B> {
    backend: B,
    read_only: bool,
    recovery_path: PathBuf,
    owner_id: Option<String>,
}

impl<B: DesktopProxyBackend> DesktopSystemProxy<B> {
    pub fn new(backend: B, recovery_path: impl Into<PathBuf>) -> Self {
        Self {
            backend,
            read_only: false,
            recovery_path: recovery_path.into(),
            owner_id: Some(process_proxy_owner_id().to_owned()),
        }
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn with_owner_id(mut self, owner_id: impl Into<String>) -> Self {
        self.owner_id = Some(owner_id.into());
        self
    }

    pub fn set_read_only(&mut self) {
        self.read_only = true;
    }

    pub fn recovery_pending(&self) -> bool {
        !self.read_only && self.recovery_path.is_file()
    }

    pub fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        Ok(vec![DEFAULT_DESKTOP_SERVICE.into()])
    }

    #[cfg(not(target_os = "macos"))]
    pub fn active_network_services(&mut self) -> Result<Vec<String>, AppError> {
        self.list_network_services()
    }

    fn read_record(
        &mut self,
        services: &[String],
        linux_backend_hint: Option<&str>,
    ) -> Result<DesktopRecoveryRecord, AppError> {
        let service_name = services
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_DESKTOP_SERVICE.into());
        let snap = self.backend.read_service(&service_name, linux_backend_hint)?;
        Ok(DesktopRecoveryRecord {
            state: SystemProxyState {
                services: vec![snap.service],
                recovery_pending: self.recovery_pending(),
            },
            windows_auto_detect: snap.auto_detect,
            linux_backend: snap.linux_backend,
            owner_id: None,
            applied_target: None,
        })
    }

    pub fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        self.read_record(services, None).map(|record| record.state)
    }

    pub fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        self.configure_with_snapshot(services, target)
            .map(|(_, state)| state)
    }

    pub fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        validate_services(services)?;
        let effective_target = match target {
            SystemProxyTarget::Manual { endpoint, bypass } => {
                ProxyEndpoint::new(&endpoint.host, endpoint.port)?;
                for domain in bypass {
                    validate_argument("proxy bypass domain", domain)?;
                }
                #[cfg(target_os = "windows")]
                let bypass = crate::domain::translate_windows_bypass_entries(bypass)?;
                #[cfg(not(target_os = "windows"))]
                let bypass = bypass.clone();
                SystemProxyTarget::Manual {
                    endpoint: endpoint.clone(),
                    bypass,
                }
            }
            SystemProxyTarget::Pac { url } => {
                validate_argument("PAC URL", url)?;
                SystemProxyTarget::Pac { url: url.clone() }
            }
        };

        let previous = self.read_record(services, None)?;
        let created_record = !self.recovery_path.exists();
        if created_record {
            let mut initial = previous.clone();
            initial.owner_id = self.owner_id.clone();
            initial.applied_target = Some(effective_target.clone());
            write_desktop_recovery(&self.recovery_path, &initial)?;
        }

        let service_name = services
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_DESKTOP_SERVICE.into());
        let prev_service = previous.state.services.first();

        let desired_service = match &effective_target {
            SystemProxyTarget::Manual { endpoint, bypass } => {
                let protocol = ProxyProtocolState {
                    enabled: true,
                    endpoint: endpoint.clone(),
                };
                SystemProxyServiceState {
                    service: service_name,
                    web: protocol.clone(),
                    secure_web: protocol.clone(),
                    socks: protocol,
                    auto_proxy: AutoProxyState {
                        enabled: false,
                        url: prev_service.and_then(|s| s.auto_proxy.url.clone()),
                    },
                    bypass: bypass.clone(),
                }
            }
            SystemProxyTarget::Pac { url } => {
                let keep_or_empty = |prev: Option<&ProxyProtocolState>| ProxyProtocolState {
                    enabled: false,
                    endpoint: prev
                        .map(|p| p.endpoint.clone())
                        .unwrap_or_else(empty_endpoint),
                };
                SystemProxyServiceState {
                    service: service_name,
                    web: keep_or_empty(prev_service.map(|s| &s.web)),
                    secure_web: keep_or_empty(prev_service.map(|s| &s.secure_web)),
                    socks: keep_or_empty(prev_service.map(|s| &s.socks)),
                    auto_proxy: AutoProxyState {
                        enabled: true,
                        url: Some(url.clone()),
                    },
                    bypass: prev_service.map(|s| s.bypass.clone()).unwrap_or_default(),
                }
            }
        };

        let desired_snapshot = DesktopServiceSnapshot {
            service: desired_service,
            // Explicitly disable WPAD auto-detect while Verge owns system proxy so
            // WPAD never overrides Manual/PAC, and restore the saved flag on disable.
            auto_detect: previous.windows_auto_detect.map(|_| false),
            linux_backend: previous.linux_backend.clone(),
        };

        let apply_result = (|| -> Result<SystemProxyState, AppError> {
            self.backend.write_service(&desired_snapshot)?;
            let updated = self.state(services)?;
            if !effective_target.matches(&updated) {
                return Err(platform_error(
                    "system proxy did not match the requested configuration after applying it",
                ));
            }
            Ok(updated)
        })();

        match apply_result {
            Ok(updated) => {
                if !created_record
                    && let Ok(mut saved) = read_desktop_recovery(&self.recovery_path)
                {
                    saved.owner_id = self.owner_id.clone();
                    saved.applied_target = Some(effective_target.clone());
                    let _ = write_desktop_recovery(&self.recovery_path, &saved);
                }
                Ok((previous.state, updated))
            }
            Err(cause) => {
                let rollback = self.restore_record_and_verify(&previous);
                if rollback.is_ok() && created_record {
                    let _ = remove_recovery(&self.recovery_path);
                }
                Err(match rollback {
                    Ok(()) => cause,
                    Err(rollback_err) => platform_error(format!(
                        "{cause}; rollback also failed: {rollback_err}"
                    )),
                })
            }
        }
    }

    pub fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        validate_services(services)?;
        if self.recovery_path.is_file() {
            let owner_id = self.owner_id.clone();
            return match self.recover_pending_if_owned(owner_id.as_deref(), None)? {
                OwnedRecoveryOutcome::Restored(state)
                | OwnedRecoveryOutcome::SkippedUserModified(state) => Ok(state),
                OwnedRecoveryOutcome::OwnedByAnotherInstance
                | OwnedRecoveryOutcome::NoPendingRecord => self.state(services),
            };
        }
        let current = self.read_record(services, None)?;
        let service_name = services
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_DESKTOP_SERVICE.into());
        let prev = current.state.services.first();
        let disabled = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: service_name,
                web: ProxyProtocolState {
                    enabled: false,
                    endpoint: prev
                        .map(|s| s.web.endpoint.clone())
                        .unwrap_or_else(empty_endpoint),
                },
                secure_web: ProxyProtocolState {
                    enabled: false,
                    endpoint: prev
                        .map(|s| s.secure_web.endpoint.clone())
                        .unwrap_or_else(empty_endpoint),
                },
                socks: ProxyProtocolState {
                    enabled: false,
                    endpoint: prev
                        .map(|s| s.socks.endpoint.clone())
                        .unwrap_or_else(empty_endpoint),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: prev.and_then(|s| s.auto_proxy.url.clone()),
                },
                bypass: prev.map(|s| s.bypass.clone()).unwrap_or_default(),
            },
            auto_detect: current.windows_auto_detect,
            linux_backend: current.linux_backend,
        };
        self.backend.write_service(&disabled)?;
        let state = self.state(services)?;
        if state.services.iter().any(|svc| {
            svc.web.enabled
                || svc.secure_web.enabled
                || svc.socks.enabled
                || svc.auto_proxy.enabled
        }) {
            return Err(platform_error(
                "system proxy remained enabled after disabling it",
            ));
        }
        Ok(state)
    }

    pub fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        let saved = read_desktop_recovery(&self.recovery_path)?;
        self.restore_record_and_verify(&saved)?;
        remove_recovery(&self.recovery_path)?;
        let services: Vec<String> = saved
            .state
            .services
            .iter()
            .map(|service| service.service.clone())
            .collect();
        self.state(&services)
    }

    /// Restore the saved snapshot only if the recovery record still belongs to
    /// `expected_owner` (when supplied) AND the live OS proxy still matches one of
    /// this instance's applied targets. If the user already replaced the proxy with
    /// another configuration, leave the live OS proxy untouched and remove the stale
    /// recovery file so later launches will not overwrite the user's new config.
    pub(crate) fn recover_pending_if_owned(
        &mut self,
        expected_owner: Option<&str>,
        expected_target: Option<&SystemProxyTarget>,
    ) -> Result<OwnedRecoveryOutcome, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        let saved = match read_desktop_recovery(&self.recovery_path) {
            Ok(saved) => saved,
            Err(error) if error.code == crate::domain::ErrorCode::NotFound => {
                return Ok(OwnedRecoveryOutcome::NoPendingRecord);
            }
            Err(error) => return Err(error),
        };
        if let Some(expected) = expected_owner
            && saved.owner_id.as_deref() != Some(expected)
        {
            return Ok(OwnedRecoveryOutcome::OwnedByAnotherInstance);
        }

        let services: Vec<String> = saved
            .state
            .services
            .iter()
            .map(|service| service.service.clone())
            .collect();
        let current = self.read_record(&services, saved.linux_backend.as_deref())?;

        let mut owned_targets: Vec<SystemProxyTarget> = Vec::new();
        if let Some(target) = expected_target {
            owned_targets.push(normalize_target_for_match(target));
        }
        if let Some(target) = &saved.applied_target {
            let normalized = normalize_target_for_match(target);
            if !owned_targets.contains(&normalized) {
                owned_targets.push(normalized);
            }
        }

        if !owned_targets.is_empty()
            && !owned_targets
                .iter()
                .any(|target| target.matches(&current.state))
        {
            remove_recovery(&self.recovery_path)?;
            let mut state = current.state;
            state.recovery_pending = false;
            return Ok(OwnedRecoveryOutcome::SkippedUserModified(state));
        }

        self.restore_record_and_verify(&saved)?;
        remove_recovery(&self.recovery_path)?;
        let restored = self.state(&services)?;
        Ok(OwnedRecoveryOutcome::Restored(restored))
    }

    pub fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        let owner_id = self.owner_id.clone();
        match self.recover_pending_if_owned(owner_id.as_deref(), None)? {
            OwnedRecoveryOutcome::Restored(state)
            | OwnedRecoveryOutcome::SkippedUserModified(state) => Ok(state),
            OwnedRecoveryOutcome::OwnedByAnotherInstance
            | OwnedRecoveryOutcome::NoPendingRecord => {
                self.state(&[DEFAULT_DESKTOP_SERVICE.into()])
            }
        }
    }

    pub fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        match self.recover_pending_if_owned(None, None)? {
            OwnedRecoveryOutcome::Restored(state)
            | OwnedRecoveryOutcome::SkippedUserModified(state) => Ok(state),
            OwnedRecoveryOutcome::OwnedByAnotherInstance
            | OwnedRecoveryOutcome::NoPendingRecord => {
                self.state(&[DEFAULT_DESKTOP_SERVICE.into()])
            }
        }
    }

    pub fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        let Some(target) = state.services.first() else {
            return Ok(());
        };
        // Preserve the current live WPAD/backend flags rather than reading the
        // initial pre-Verge recovery record, so mid-session settings-save rollbacks
        // never resurrect WPAD while Verge still owns system proxy.
        let live = self.backend.read_service(&target.service, None).ok();
        self.backend.write_service(&DesktopServiceSnapshot {
            service: target.clone(),
            auto_detect: live.as_ref().and_then(|snap| snap.auto_detect),
            linux_backend: live.and_then(|snap| snap.linux_backend),
        })?;
        if self.recovery_path.is_file()
            && let Some(restored_target) = infer_target_from_service(target)
            && let Ok(mut saved) = read_desktop_recovery(&self.recovery_path)
            && (self.owner_id.is_none() || saved.owner_id == self.owner_id)
        {
            saved.applied_target = Some(restored_target);
            let _ = write_desktop_recovery(&self.recovery_path, &saved);
        }
        Ok(())
    }

    fn restore_record_and_verify(&mut self, saved: &DesktopRecoveryRecord) -> Result<(), AppError> {
        let Some(target) = saved.state.services.first() else {
            return Ok(());
        };
        self.backend.write_service(&DesktopServiceSnapshot {
            service: target.clone(),
            auto_detect: saved.windows_auto_detect,
            linux_backend: saved.linux_backend.clone(),
        })?;
        let services: Vec<String> = saved
            .state
            .services
            .iter()
            .map(|service| service.service.clone())
            .collect();
        let restored = self.read_record(&services, saved.linux_backend.as_deref())?;
        verify_restored_record(saved, &restored)
    }

    pub fn remap_endpoints(
        &mut self,
        services: &[String],
        old_http: &ProxyEndpoint,
        old_socks: Option<&ProxyEndpoint>,
        new: &ProxyEndpoint,
    ) -> Result<(), AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        let current = self.read_record(services, None)?;
        let Some(mut service) = current.state.services.into_iter().next() else {
            return Ok(());
        };
        let mut changed = false;
        if service.web.enabled && &service.web.endpoint == old_http {
            service.web.endpoint = new.clone();
            changed = true;
        }
        if service.secure_web.enabled && &service.secure_web.endpoint == old_http {
            service.secure_web.endpoint = new.clone();
            changed = true;
        }
        let socks_target = old_socks.unwrap_or(old_http);
        if service.socks.enabled && &service.socks.endpoint == socks_target {
            service.socks.endpoint = new.clone();
            changed = true;
        }
        if changed {
            self.backend.write_service(&DesktopServiceSnapshot {
                service,
                auto_detect: current.windows_auto_detect,
                linux_backend: current.linux_backend,
            })?;
            if self.recovery_path.is_file()
                && let Ok(mut saved) = read_desktop_recovery(&self.recovery_path)
                && let Some(SystemProxyTarget::Manual { endpoint, .. }) =
                    saved.applied_target.as_mut()
                && endpoint == old_http
            {
                *endpoint = new.clone();
                let _ = write_desktop_recovery(&self.recovery_path, &saved);
            }
        }
        Ok(())
    }
}

impl<B: DesktopProxyBackend> SystemProxyPlatform for DesktopSystemProxy<B> {
    fn configure(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::configure(self, services, target)
    }

    fn configure_with_snapshot(
        &mut self,
        services: &[String],
        target: &SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        DesktopSystemProxy::configure_with_snapshot(self, services, target)
    }

    fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
        DesktopSystemProxy::restore_snapshot(self, state)
    }

    fn state(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::state(self, services)
    }

    fn recovery_pending(&self) -> bool {
        DesktopSystemProxy::recovery_pending(self)
    }

    fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
        DesktopSystemProxy::list_network_services(self)
    }

    fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::disable(self, services)
    }

    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::recover_pending(self)
    }

    fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::recover_owned(self)
    }

    fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        DesktopSystemProxy::recover_stale_on_startup(self)
    }
}

fn infer_target_from_service(service: &SystemProxyServiceState) -> Option<SystemProxyTarget> {
    if service.auto_proxy.enabled
        && !service.web.enabled
        && !service.secure_web.enabled
        && !service.socks.enabled
        && let Some(url) = service.auto_proxy.url.as_ref().filter(|u| !u.is_empty())
    {
        return Some(SystemProxyTarget::Pac { url: url.clone() });
    }
    if service.web.enabled
        && service.secure_web.enabled
        && service.socks.enabled
        && !service.auto_proxy.enabled
        && service.web.endpoint == service.secure_web.endpoint
        && service.web.endpoint == service.socks.endpoint
    {
        return Some(SystemProxyTarget::Manual {
            endpoint: service.web.endpoint.clone(),
            bypass: service.bypass.clone(),
        });
    }
    None
}

fn normalize_target_for_match(target: &SystemProxyTarget) -> SystemProxyTarget {
    #[cfg(target_os = "windows")]
    if let SystemProxyTarget::Manual { endpoint, bypass } = target
        && let Ok(translated) = crate::domain::translate_windows_bypass_entries(bypass)
    {
        return SystemProxyTarget::Manual {
            endpoint: endpoint.clone(),
            bypass: translated,
        };
    }
    target.clone()
}

fn empty_endpoint() -> ProxyEndpoint {
    ProxyEndpoint {
        host: String::new(),
        port: 0,
    }
}

#[cfg(all(
    not(target_os = "macos"),
    not(target_os = "windows"),
    not(target_os = "linux")
))]
fn empty_service_state(service: &str) -> SystemProxyServiceState {
    let protocol = ProxyProtocolState {
        enabled: false,
        endpoint: empty_endpoint(),
    };
    SystemProxyServiceState {
        service: service.to_owned(),
        web: protocol.clone(),
        secure_web: protocol.clone(),
        socks: protocol,
        auto_proxy: AutoProxyState {
            enabled: false,
            url: None,
        },
        bypass: Vec::new(),
    }
}

pub(crate) fn format_bypass(domains: &[String], separator: char) -> String {
    let mut out = String::new();
    for (index, domain) in domains.iter().enumerate() {
        if index > 0 {
            out.push(separator);
        }
        out.push_str(domain);
    }
    out
}

pub(crate) fn parse_bypass(raw: &str, separator: char) -> Vec<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_prefix("@as")
        .map(str::trim)
        .unwrap_or(trimmed);
    let trimmed = trimmed.strip_prefix('[').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix(']').unwrap_or(trimmed);
    trimmed
        .split([separator, ',', ';'])
        .map(|entry| entry.trim().trim_matches('\'').trim_matches('"'))
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn format_host_port(endpoint: &ProxyEndpoint) -> String {
    if endpoint.host.is_empty() || endpoint.port == 0 {
        return String::new();
    }
    let host = endpoint.host.trim_matches(['[', ']']);
    if host.contains(':') {
        format!("[{host}]:{}", endpoint.port)
    } else {
        format!("{host}:{}", endpoint.port)
    }
}

pub(crate) fn parse_host_port(raw: &str) -> Result<ProxyEndpoint, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(empty_endpoint());
    }
    let (host, port_str) = if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((h, after)) = rest.split_once("]:") else {
            return Err(platform_error(format!(
                "existing system proxy setting '{trimmed}' uses an invalid IPv6 host:port format"
            )));
        };
        (h, after)
    } else {
        let Some((h, p)) = trimmed.rsplit_once(':') else {
            return Err(platform_error(format!(
                "existing system proxy setting '{trimmed}' is missing a port"
            )));
        };
        if h.contains(':') {
            return Err(platform_error(format!(
                "existing system proxy setting '{trimmed}' uses an unbracketed IPv6 address"
            )));
        }
        (h, p)
    };
    let port: u16 = port_str.parse().map_err(|_| {
        platform_error(format!(
            "existing system proxy setting '{trimmed}' has an invalid port"
        ))
    })?;
    if host.is_empty() || port == 0 {
        return Err(platform_error(format!(
            "existing system proxy setting '{trimmed}' has an empty host or zero port"
        )));
    }
    Ok(ProxyEndpoint {
        host: host.to_owned(),
        port,
    })
}

#[cfg(any(target_os = "windows", test))]
/// Parses a Windows `ProxyServer` value (`host:port`, `[ipv6]:port`, or
/// per-protocol `http=...;https=...;socks=...`). Refuses unknown schemes such
/// as `ftp=...` or malformed entries so Verge never silently clobbers them.
pub(crate) fn parse_windows_proxy_server(
    raw: &str,
) -> Result<(ProxyEndpoint, ProxyEndpoint, ProxyEndpoint), AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok((empty_endpoint(), empty_endpoint(), empty_endpoint()));
    }
    if !trimmed.contains('=') && !trimmed.contains(';') {
        let ep = parse_host_port(trimmed)?;
        return Ok((ep.clone(), ep.clone(), ep));
    }
    let mut web = empty_endpoint();
    let mut secure_web = empty_endpoint();
    let mut socks = empty_endpoint();
    let mut seen_any = false;
    for part in trimmed.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((scheme, value)) = part.split_once('=') else {
            return Err(platform_error(format!(
                "existing Windows proxy setting '{trimmed}' uses an unsupported format; clear or simplify it before letting Verge manage system proxy"
            )));
        };
        let ep = parse_host_port(value)?;
        match scheme.trim().to_ascii_lowercase().as_str() {
            "http" => web = ep,
            "https" => secure_web = ep,
            "socks" => socks = ep,
            other => {
                return Err(platform_error(format!(
                    "existing Windows proxy setting contains unsupported protocol '{other}' in '{trimmed}'; clear or simplify it before letting Verge manage system proxy"
                )));
            }
        }
        seen_any = true;
    }
    if !seen_any {
        return Ok((empty_endpoint(), empty_endpoint(), empty_endpoint()));
    }
    Ok((web, secure_web, socks))
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn format_windows_proxy_server(
    web: &ProxyEndpoint,
    secure_web: &ProxyEndpoint,
    socks: &ProxyEndpoint,
) -> String {
    let w = format_host_port(web);
    let s = format_host_port(secure_web);
    let k = format_host_port(socks);
    if w.is_empty() && s.is_empty() && k.is_empty() {
        return String::new();
    }
    if w == s && s == k {
        return w;
    }
    let mut parts = Vec::new();
    if !w.is_empty() {
        parts.push(format!("http={w}"));
    }
    if !s.is_empty() {
        parts.push(format!("https={s}"));
    }
    if !k.is_empty() {
        parts.push(format!("socks={k}"));
    }
    parts.join(";")
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn format_gsettings_string(value: &str) -> String {
    let escaped = value.replace('\\', r"\\").replace('\'', r"\'");
    format!("'{escaped}'")
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn format_gsettings_bypass(domains: &[String]) -> String {
    if domains.is_empty() {
        return "[]".into();
    }
    let items: Vec<String> = domains
        .iter()
        .map(|domain| format_gsettings_string(domain.trim()))
        .collect();
    format!("[{}]", items.join(", "))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn is_kde_desktop(xdg_current_desktop: &str) -> bool {
    xdg_current_desktop
        .split(':')
        .any(|segment| segment.trim().eq_ignore_ascii_case("kde"))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_kde_proxy_mode(raw: &str) -> Result<(bool, bool), AppError> {
    match raw.trim() {
        "" | "0" => Ok((false, false)),
        "1" => Ok((true, false)),
        "2" => Ok((false, true)),
        other => Err(platform_error(format!(
            "existing KDE proxy mode (ProxyType={other}) is not managed by Verge; switch KDE proxy mode to None, Manual, or PAC before letting Verge manage system proxy"
        ))),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_gnome_proxy_mode(mode: &str) -> Result<(bool, bool), AppError> {
    match mode.trim() {
        "none" | "" => Ok((false, false)),
        "manual" => Ok((true, false)),
        "auto" => Ok((false, true)),
        other => Err(platform_error(format!(
            "existing GNOME proxy mode '{other}' is not managed by Verge; switch proxy mode to none, manual, or auto before letting Verge manage system proxy"
        ))),
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_kde_proxy_entry(raw: &str) -> Result<ProxyEndpoint, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(empty_endpoint());
    }
    let stripped = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .or_else(|| trimmed.strip_prefix("socks://"))
        .unwrap_or(trimmed);
    if let Some((host, port_str)) = stripped.split_once(' ') {
        let host = host.trim().trim_matches(['[', ']', '\'']);
        let port: u16 = port_str.trim().parse().map_err(|_| {
            platform_error(format!("invalid KDE proxy port in '{trimmed}'"))
        })?;
        return Ok(ProxyEndpoint {
            host: host.to_owned(),
            port,
        });
    }
    parse_host_port(stripped)
}

fn verify_restored_record(
    expected: &DesktopRecoveryRecord,
    actual: &DesktopRecoveryRecord,
) -> Result<(), AppError> {
    let Some(exp) = expected.state.services.first() else {
        return Ok(());
    };
    let Some(act) = actual.state.services.first() else {
        return Err(platform_error(
            "system proxy recovery readback returned no service state",
        ));
    };
    let proto_matches = |e: &ProxyProtocolState, a: &ProxyProtocolState| {
        e.enabled == a.enabled && e.endpoint == a.endpoint
    };
    let manual_ok = proto_matches(&exp.web, &act.web)
        && proto_matches(&exp.secure_web, &act.secure_web)
        && proto_matches(&exp.socks, &act.socks);
    let pac_ok = exp.auto_proxy.enabled == act.auto_proxy.enabled
        && exp.auto_proxy.url == act.auto_proxy.url;
    let bypass_ok = exp.bypass == act.bypass;
    let auto_detect_ok = expected.windows_auto_detect.is_none()
        || expected.windows_auto_detect == actual.windows_auto_detect;
    if manual_ok && pac_ok && bypass_ok && auto_detect_ok {
        Ok(())
    } else {
        Err(platform_error(
            "system proxy did not match the recovery snapshot after restoring it",
        ))
    }
}

#[cfg(target_os = "windows")]
mod windows_native {
    use super::*;
    use std::ffi::{OsStr, c_void};
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Networking::WinInet::{
        INTERNET_OPTION_PER_CONNECTION_OPTION, INTERNET_OPTION_PROXY_SETTINGS_CHANGED,
        INTERNET_OPTION_REFRESH, INTERNET_PER_CONN_AUTOCONFIG_URL, INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_OPTION_LISTW, INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTIONW_0,
        INTERNET_PER_CONN_PROXY_BYPASS, INTERNET_PER_CONN_PROXY_SERVER, InternetQueryOptionW,
        InternetSetOptionW, PROXY_TYPE_AUTO_DETECT, PROXY_TYPE_AUTO_PROXY_URL, PROXY_TYPE_DIRECT,
        PROXY_TYPE_PROXY,
    };

    fn wide_null(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe fn take_wininet_pwstr(ptr: *mut u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while unsafe { *ptr.add(len) } != 0 && len < 65_536 {
            len += 1;
        }
        let out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
        unsafe {
            GlobalFree(ptr.cast::<c_void>());
        }
        out
    }

    pub fn read_wininet_proxy(service: &str) -> Result<DesktopServiceSnapshot, AppError> {
        let mut options = [
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_FLAGS,
                Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: 0 },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_SERVER,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: std::ptr::null_mut(),
                },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_BYPASS,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: std::ptr::null_mut(),
                },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_AUTOCONFIG_URL,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: std::ptr::null_mut(),
                },
            },
        ];
        let mut list = INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            pszConnection: std::ptr::null_mut(),
            dwOptionCount: options.len() as u32,
            dwOptionError: 0,
            pOptions: options.as_mut_ptr(),
        };
        let mut list_size = size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32;
        let ok = unsafe {
            InternetQueryOptionW(
                std::ptr::null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&raw mut list).cast::<c_void>(),
                &raw mut list_size,
            )
        };
        if ok == 0 {
            return Err(platform_error(format!(
                "InternetQueryOptionW failed while reading Windows system proxy: {}",
                std::io::Error::last_os_error()
            )));
        }

        let flags = unsafe { options[0].Value.dwValue };
        let server_raw = unsafe { take_wininet_pwstr(options[1].Value.pszValue) };
        let bypass_raw = unsafe { take_wininet_pwstr(options[2].Value.pszValue) };
        let auto_url_raw = unsafe { take_wininet_pwstr(options[3].Value.pszValue) };

        let manual_enabled = (flags & PROXY_TYPE_PROXY) != 0;
        let auto_detect = (flags & PROXY_TYPE_AUTO_DETECT) != 0;
        let (web_ep, secure_ep, socks_ep) = parse_windows_proxy_server(&server_raw)?;
        let auto_url = (!auto_url_raw.trim().is_empty()).then(|| auto_url_raw.trim().to_owned());
        let auto_enabled = (flags & PROXY_TYPE_AUTO_PROXY_URL) != 0 && auto_url.is_some();

        Ok(DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: service.to_owned(),
                web: ProxyProtocolState {
                    enabled: manual_enabled && !web_ep.host.is_empty() && web_ep.port > 0,
                    endpoint: web_ep,
                },
                secure_web: ProxyProtocolState {
                    enabled: manual_enabled && !secure_ep.host.is_empty() && secure_ep.port > 0,
                    endpoint: secure_ep,
                },
                socks: ProxyProtocolState {
                    enabled: manual_enabled && !socks_ep.host.is_empty() && socks_ep.port > 0,
                    endpoint: socks_ep,
                },
                auto_proxy: AutoProxyState {
                    enabled: auto_enabled,
                    url: auto_url,
                },
                bypass: parse_bypass(&bypass_raw, ';'),
            },
            auto_detect: Some(auto_detect),
            linux_backend: None,
        })
    }

    pub fn write_wininet_proxy(snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
        let state = &snapshot.service;
        let manual_on = state.web.enabled || state.secure_web.enabled || state.socks.enabled;
        let auto_on = state.auto_proxy.enabled
            && state
                .auto_proxy
                .url
                .as_deref()
                .is_some_and(|u| !u.trim().is_empty());

        let mut flags = PROXY_TYPE_DIRECT;
        if manual_on {
            flags |= PROXY_TYPE_PROXY;
        }
        if auto_on {
            flags |= PROXY_TYPE_AUTO_PROXY_URL;
        }
        if snapshot.auto_detect == Some(true) {
            flags |= PROXY_TYPE_AUTO_DETECT;
        }

        let server_str = format_windows_proxy_server(
            &state.web.endpoint,
            &state.secure_web.endpoint,
            &state.socks.endpoint,
        );
        let normalized_bypass = crate::domain::translate_windows_bypass_entries(&state.bypass)?;
        let bypass_str = format_bypass(&normalized_bypass, ';');
        let auto_url_str = state.auto_proxy.url.as_deref().unwrap_or("");

        let mut server_w = wide_null(&server_str);
        let mut bypass_w = wide_null(&bypass_str);
        let mut auto_w = wide_null(auto_url_str);

        let mut options = [
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_FLAGS,
                Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: flags },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_SERVER,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: server_w.as_mut_ptr(),
                },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_PROXY_BYPASS,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: bypass_w.as_mut_ptr(),
                },
            },
            INTERNET_PER_CONN_OPTIONW {
                dwOption: INTERNET_PER_CONN_AUTOCONFIG_URL,
                Value: INTERNET_PER_CONN_OPTIONW_0 {
                    pszValue: auto_w.as_mut_ptr(),
                },
            },
        ];

        let mut list = INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            pszConnection: std::ptr::null_mut(),
            dwOptionCount: options.len() as u32,
            dwOptionError: 0,
            pOptions: options.as_mut_ptr(),
        };

        unsafe {
            if InternetSetOptionW(
                std::ptr::null(),
                INTERNET_OPTION_PER_CONNECTION_OPTION,
                (&raw mut list).cast::<c_void>(),
                size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
            ) == 0
            {
                return Err(platform_error(format!(
                    "InternetSetOptionW(PER_CONNECTION_OPTION) failed (dwOptionError={}): {}",
                    list.dwOptionError,
                    std::io::Error::last_os_error()
                )));
            }
            if InternetSetOptionW(
                std::ptr::null(),
                INTERNET_OPTION_PROXY_SETTINGS_CHANGED,
                std::ptr::null(),
                0,
            ) == 0
            {
                return Err(platform_error(format!(
                    "InternetSetOptionW(PROXY_SETTINGS_CHANGED) failed: {}",
                    std::io::Error::last_os_error()
                )));
            }
            if InternetSetOptionW(
                std::ptr::null(),
                INTERNET_OPTION_REFRESH,
                std::ptr::null(),
                0,
            ) == 0
            {
                return Err(platform_error(format!(
                    "InternetSetOptionW(REFRESH) failed: {}",
                    std::io::Error::last_os_error()
                )));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux_native {
    use super::*;
    use std::env;
    use std::path::PathBuf;
    use std::process::Command;

    const GNOME_PROXY_SCHEMA: &str = "org.gnome.system.proxy";

    fn sanitized_command(program: &str) -> Command {
        let mut command = Command::new(program);
        if env::var_os("APPIMAGE").is_some() {
            command.env_remove("LD_LIBRARY_PATH");
        }
        command
    }

    fn run_checked(command: &mut Command, label: &str) -> Result<String, AppError> {
        let output = command
            .output()
            .map_err(|error| platform_error(format!("failed to invoke {label}: {error}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(platform_error(format!(
                "{label} exited with {}: {stderr}",
                output.status
            )));
        }
        String::from_utf8(output.stdout)
            .map(|s| s.trim().to_owned())
            .map_err(|error| platform_error(format!("{label} returned non-UTF-8 output: {error}")))
    }

    fn strip_gvariant_quotes(raw: &str) -> String {
        let trimmed = raw.trim();
        let inner = trimmed
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .unwrap_or(trimmed);
        inner.replace(r"\'", "'").replace(r"\\", r"\")
    }

    fn use_kde() -> bool {
        env::var("XDG_CURRENT_DESKTOP")
            .map(|v| is_kde_desktop(&v))
            .unwrap_or(false)
    }

    fn kde_kioslaverc_path() -> Result<PathBuf, AppError> {
        if let Some(dir) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(dir).join("kioslaverc"));
        }
        let home = env::var_os("HOME")
            .ok_or_else(|| platform_error("HOME is not set; cannot locate KDE kioslaverc"))?;
        Ok(PathBuf::from(home).join(".config").join("kioslaverc"))
    }

    fn command_exists(name: &str) -> bool {
        if let Some(paths) = env::var_os("PATH") {
            for dir in env::split_paths(&paths) {
                if dir.join(name).is_file() {
                    return true;
                }
            }
        }
        std::path::Path::new("/usr/bin").join(name).is_file()
    }

    fn kde_tool(base: &str) -> String {
        let preferred = if env::var("KDE_SESSION_VERSION").as_deref() == Ok("5") {
            [format!("{base}5"), format!("{base}6")]
        } else {
            [format!("{base}6"), format!("{base}5")]
        };
        for candidate in &preferred {
            if command_exists(candidate) {
                return candidate.clone();
            }
        }
        preferred[0].clone()
    }

    fn read_gnome_protocol(protocol: &str) -> Result<ProxyEndpoint, AppError> {
        let schema = format!("{GNOME_PROXY_SCHEMA}.{protocol}");
        let host_raw = run_checked(
            sanitized_command("gsettings").args(["get", &schema, "host"]),
            "gsettings get host",
        )?;
        let port_raw = run_checked(
            sanitized_command("gsettings").args(["get", &schema, "port"]),
            "gsettings get port",
        )?;
        let host = strip_gvariant_quotes(&host_raw);
        let port = port_raw.trim().parse::<u16>().unwrap_or(0);
        if host.is_empty() || port == 0 {
            return Ok(empty_endpoint());
        }
        Ok(ProxyEndpoint { host, port })
    }

    fn write_gnome_protocol(protocol: &str, endpoint: &ProxyEndpoint) -> Result<(), AppError> {
        let schema = format!("{GNOME_PROXY_SCHEMA}.{protocol}");
        let host = format_gsettings_string(&endpoint.host);
        let port = endpoint.port.to_string();
        run_checked(
            sanitized_command("gsettings").args(["set", &schema, "host", &host]),
            "gsettings set host",
        )?;
        run_checked(
            sanitized_command("gsettings").args(["set", &schema, "port", &port]),
            "gsettings set port",
        )?;
        Ok(())
    }

    pub fn read_linux_proxy(
        service: &str,
        backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        let is_kde = match backend_hint {
            Some("kde") => true,
            Some("gnome") => false,
            _ => use_kde(),
        };
        let (svc, backend_name) = if is_kde {
            (read_kde_proxy(service)?, "kde")
        } else {
            (read_gnome_proxy(service)?, "gnome")
        };
        Ok(DesktopServiceSnapshot {
            service: svc,
            auto_detect: None,
            linux_backend: Some(backend_name.to_owned()),
        })
    }

    fn read_gnome_proxy(service: &str) -> Result<SystemProxyServiceState, AppError> {
        let mode_raw = run_checked(
            sanitized_command("gsettings").args(["get", GNOME_PROXY_SCHEMA, "mode"]),
            "gsettings get mode",
        )?;
        let mode = strip_gvariant_quotes(&mode_raw);
        let (manual_enabled, auto_enabled) = parse_gnome_proxy_mode(&mode)?;

        let web_ep = read_gnome_protocol("http")?;
        let secure_ep = read_gnome_protocol("https")?;
        let socks_ep = read_gnome_protocol("socks")?;
        let bypass_raw = run_checked(
            sanitized_command("gsettings").args(["get", GNOME_PROXY_SCHEMA, "ignore-hosts"]),
            "gsettings get ignore-hosts",
        )?;
        let auto_url_raw = run_checked(
            sanitized_command("gsettings").args(["get", GNOME_PROXY_SCHEMA, "autoconfig-url"]),
            "gsettings get autoconfig-url",
        )?;
        let auto_url_str = strip_gvariant_quotes(&auto_url_raw);
        let auto_url = (!auto_url_str.is_empty()).then_some(auto_url_str);

        Ok(SystemProxyServiceState {
            service: service.to_owned(),
            web: ProxyProtocolState {
                enabled: manual_enabled && !web_ep.host.is_empty() && web_ep.port > 0,
                endpoint: web_ep,
            },
            secure_web: ProxyProtocolState {
                enabled: manual_enabled && !secure_ep.host.is_empty() && secure_ep.port > 0,
                endpoint: secure_ep,
            },
            socks: ProxyProtocolState {
                enabled: manual_enabled && !socks_ep.host.is_empty() && socks_ep.port > 0,
                endpoint: socks_ep,
            },
            auto_proxy: AutoProxyState {
                enabled: auto_enabled && auto_url.is_some(),
                url: auto_url,
            },
            bypass: parse_bypass(&bypass_raw, ','),
        })
    }

    fn write_gnome_proxy(state: &SystemProxyServiceState) -> Result<(), AppError> {
        let manual_on = state.web.enabled || state.secure_web.enabled || state.socks.enabled;
        let auto_on = state.auto_proxy.enabled
            && state
                .auto_proxy
                .url
                .as_deref()
                .is_some_and(|u| !u.trim().is_empty());

        write_gnome_protocol("http", &state.web.endpoint)?;
        write_gnome_protocol("https", &state.secure_web.endpoint)?;
        write_gnome_protocol("socks", &state.socks.endpoint)?;

        let bypass_val = format_gsettings_bypass(&state.bypass);
        run_checked(
            sanitized_command("gsettings").args([
                "set",
                GNOME_PROXY_SCHEMA,
                "ignore-hosts",
                &bypass_val,
            ]),
            "gsettings set ignore-hosts",
        )?;
        let auto_val = format_gsettings_string(state.auto_proxy.url.as_deref().unwrap_or(""));
        run_checked(
            sanitized_command("gsettings").args([
                "set",
                GNOME_PROXY_SCHEMA,
                "autoconfig-url",
                &auto_val,
            ]),
            "gsettings set autoconfig-url",
        )?;

        let mode = if auto_on {
            "'auto'"
        } else if manual_on {
            "'manual'"
        } else {
            "'none'"
        };
        run_checked(
            sanitized_command("gsettings").args(["set", GNOME_PROXY_SCHEMA, "mode", mode]),
            "gsettings set mode",
        )?;
        Ok(())
    }

    fn read_kde_proxy(service: &str) -> Result<SystemProxyServiceState, AppError> {
        let config = kde_kioslaverc_path()?;
        let config_str = config
            .to_str()
            .ok_or_else(|| platform_error("KDE kioslaverc path is not valid UTF-8"))?;
        let reader = kde_tool("kreadconfig");
        let read_key = |key: &str| -> Result<String, AppError> {
            run_checked(
                sanitized_command(&reader).args([
                    "--file",
                    config_str,
                    "--group",
                    "Proxy Settings",
                    "--key",
                    key,
                ]),
                &format!("{reader} {key}"),
            )
        };
        let mode = read_key("ProxyType")?;
        let (manual_enabled, auto_enabled) = parse_kde_proxy_mode(&mode)?;
        let web_ep = parse_kde_proxy_entry(&read_key("httpProxy")?)?;
        let secure_ep = parse_kde_proxy_entry(&read_key("httpsProxy")?)?;
        let socks_ep = parse_kde_proxy_entry(&read_key("socksProxy")?)?;
        let bypass_raw = read_key("NoProxyFor")?;
        let auto_raw = read_key("Proxy Config Script")?;
        let auto_url = (!auto_raw.trim().is_empty()).then(|| auto_raw.trim().to_owned());

        Ok(SystemProxyServiceState {
            service: service.to_owned(),
            web: ProxyProtocolState {
                enabled: manual_enabled && !web_ep.host.is_empty() && web_ep.port > 0,
                endpoint: web_ep,
            },
            secure_web: ProxyProtocolState {
                enabled: manual_enabled && !secure_ep.host.is_empty() && secure_ep.port > 0,
                endpoint: secure_ep,
            },
            socks: ProxyProtocolState {
                enabled: manual_enabled && !socks_ep.host.is_empty() && socks_ep.port > 0,
                endpoint: socks_ep,
            },
            auto_proxy: AutoProxyState {
                enabled: auto_enabled && auto_url.is_some(),
                url: auto_url,
            },
            bypass: parse_bypass(&bypass_raw, ','),
        })
    }

    fn format_kde_proxy(scheme: &str, endpoint: &ProxyEndpoint) -> String {
        if endpoint.host.is_empty() || endpoint.port == 0 {
            return String::new();
        }
        let host = endpoint.host.trim_matches(['[', ']']);
        if host.contains(':') {
            format!("{scheme}://[{host}] {}", endpoint.port)
        } else {
            format!("{scheme}://{host} {}", endpoint.port)
        }
    }

    pub fn write_linux_proxy(
        state: &SystemProxyServiceState,
        backend_hint: Option<&str>,
    ) -> Result<(), AppError> {
        let is_kde = match backend_hint {
            Some("kde") => true,
            Some("gnome") => false,
            _ => use_kde(),
        };
        if !is_kde {
            return write_gnome_proxy(state);
        }
        let config = kde_kioslaverc_path()?;
        if let Some(parent) = config.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let config_str = config
            .to_str()
            .ok_or_else(|| platform_error("KDE kioslaverc path is not valid UTF-8"))?;
        let writer = kde_tool("kwriteconfig");
        let write_key = |key: &str, value: &str| -> Result<(), AppError> {
            run_checked(
                sanitized_command(&writer).args([
                    "--file",
                    config_str,
                    "--group",
                    "Proxy Settings",
                    "--key",
                    key,
                    value,
                ]),
                &format!("{writer} {key}"),
            )
            .map(|_| ())
        };

        let manual_on = state.web.enabled || state.secure_web.enabled || state.socks.enabled;
        let auto_on = state.auto_proxy.enabled
            && state
                .auto_proxy
                .url
                .as_deref()
                .is_some_and(|u| !u.trim().is_empty());
        let mode = if auto_on {
            "2"
        } else if manual_on {
            "1"
        } else {
            "0"
        };

        write_key("httpProxy", &format_kde_proxy("http", &state.web.endpoint))?;
        write_key(
            "httpsProxy",
            &format_kde_proxy("http", &state.secure_web.endpoint),
        )?;
        write_key(
            "socksProxy",
            &format_kde_proxy("socks", &state.socks.endpoint),
        )?;
        write_key("NoProxyFor", &format_bypass(&state.bypass, ','))?;
        write_key(
            "Proxy Config Script",
            state.auto_proxy.url.as_deref().unwrap_or(""),
        )?;
        write_key("ProxyType", mode)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ErrorCode;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "verge-desktop-proxy-test-{label}-{}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct FakeBackend {
        snapshot: Option<DesktopServiceSnapshot>,
        fail_writes: usize,
        ignore_writes: bool,
    }

    impl FakeBackend {
        fn with_snapshot(snapshot: DesktopServiceSnapshot) -> Self {
            Self {
                snapshot: Some(snapshot),
                fail_writes: 0,
                ignore_writes: false,
            }
        }
    }

    impl DesktopProxyBackend for FakeBackend {
        fn read_service(
            &mut self,
            service: &str,
            linux_backend_hint: Option<&str>,
        ) -> Result<DesktopServiceSnapshot, AppError> {
            Ok(self.snapshot.clone().unwrap_or_else(|| {
                let empty = ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                };
                DesktopServiceSnapshot {
                    service: SystemProxyServiceState {
                        service: service.to_owned(),
                        web: empty.clone(),
                        secure_web: empty.clone(),
                        socks: empty,
                        auto_proxy: AutoProxyState {
                            enabled: false,
                            url: None,
                        },
                        bypass: Vec::new(),
                    },
                    auto_detect: Some(false),
                    linux_backend: linux_backend_hint.map(str::to_owned),
                }
            }))
        }

        fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
            if self.fail_writes > 0 {
                self.fail_writes -= 1;
                return Err(platform_error("simulated write failure"));
            }
            if !self.ignore_writes {
                self.snapshot = Some(snapshot.clone());
            }
            Ok(())
        }
    }

    #[test]
    fn configure_disable_and_recover_preserve_distinct_per_protocol_and_auto_detect() {
        let dir = TempDir::new("lossless");
        let original = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "10.0.0.1".into(),
                        port: 8080,
                    },
                },
                secure_web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "10.0.0.2".into(),
                        port: 8443,
                    },
                },
                socks: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "::1".into(),
                        port: 1080,
                    },
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: Some("http://corp.local/saved.pac".into()),
                },
                bypass: vec!["localhost".into(), "corp.local".into()],
            },
            auto_detect: Some(true),
            linux_backend: Some("gnome".into()),
        };
        let mut proxy = DesktopSystemProxy::new(
            FakeBackend::with_snapshot(original.clone()),
            dir.0.join("recovery.json"),
        );
        let services = proxy.list_network_services().unwrap();
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };

        let (prev, active) = proxy.configure_with_snapshot(&services, &target).unwrap();
        assert_eq!(prev.services[0], original.service);
        assert!(target.matches(&active));
        assert!(proxy.recovery_pending());
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(false)
        );

        // Switching to PAC must NOT force PROXY_TYPE_AUTO_DETECT back on.
        let pac = SystemProxyTarget::Pac {
            url: "http://127.0.0.1:7897/proxy.pac".into(),
        };
        let pac_state = proxy.configure(&services, &pac).unwrap();
        assert!(pac.matches(&pac_state));
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(false)
        );

        let remapped_ep = ProxyEndpoint::new("127.0.0.1", 7898).unwrap();
        let manual_again = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };
        proxy.configure(&services, &manual_again).unwrap();
        proxy
            .remap_endpoints(
                &services,
                &ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                None,
                &remapped_ep,
            )
            .unwrap();
        let after_remap = proxy.state(&services).unwrap();
        assert_eq!(after_remap.services[0].web.endpoint, remapped_ep);
        assert_eq!(after_remap.services[0].socks.endpoint, remapped_ep);
        assert_eq!(
            format_bypass(&after_remap.services[0].bypass, ';'),
            "localhost;127.0.0.1"
        );

        let restored = proxy.disable(&services).unwrap();
        assert!(!proxy.recovery_pending());
        assert_eq!(restored.services[0], original.service);
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(true),
            "original Windows PROXY_TYPE_AUTO_DETECT must be restored losslessly"
        );
    }

    #[test]
    fn failed_apply_rolls_back_and_keeps_recovery_file_if_auto_detect_verification_fails() {
        let dir = TempDir::new("rollback");
        let backend = FakeBackend {
            ignore_writes: true,
            ..Default::default()
        };
        let mut proxy = DesktopSystemProxy::new(backend, dir.0.join("recovery.json"));
        let services = proxy.list_network_services().unwrap();
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        assert!(proxy.configure(&services, &target).is_err());
        assert!(!proxy.recovery_pending());

        // Recovery must also detect auto_detect mismatch and keep recovery.json on disk.
        let saved = DesktopRecoveryRecord {
            state: SystemProxyState {
                services: vec![SystemProxyServiceState {
                    service: DEFAULT_DESKTOP_SERVICE.into(),
                    web: ProxyProtocolState {
                        enabled: false,
                        endpoint: empty_endpoint(),
                    },
                    secure_web: ProxyProtocolState {
                        enabled: false,
                        endpoint: empty_endpoint(),
                    },
                    socks: ProxyProtocolState {
                        enabled: false,
                        endpoint: empty_endpoint(),
                    },
                    auto_proxy: AutoProxyState {
                        enabled: false,
                        url: None,
                    },
                    bypass: Vec::new(),
                }],
                recovery_pending: true,
            },
            windows_auto_detect: Some(true),
            linux_backend: None,
            owner_id: None,
            applied_target: None,
        };
        write_desktop_recovery(&dir.0.join("recovery.json"), &saved).unwrap();
        assert!(proxy.recover_pending().is_err());
        assert!(
            dir.0.join("recovery.json").is_file(),
            "recovery.json must remain on disk when restored auto_detect does not verify"
        );
    }

    #[test]
    fn read_only_dev_channel_blocks_all_writes() {
        let dir = TempDir::new("readonly");
        let mut proxy =
            DesktopSystemProxy::new(FakeBackend::default(), dir.0.join("recovery.json"));
        proxy.set_read_only();
        let services = proxy.list_network_services().unwrap();
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec![],
        };
        assert_eq!(
            proxy.configure(&services, &target).unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            proxy.disable(&services).unwrap_err().code,
            ErrorCode::PermissionDenied
        );
    }

    #[test]
    fn windows_proxy_server_and_ipv6_parsing_and_formatting() {
        let (w, s, k) = parse_windows_proxy_server("[::1]:7897").unwrap();
        assert_eq!(w.host, "::1");
        assert_eq!(w.port, 7897);
        assert_eq!(format_windows_proxy_server(&w, &s, &k), "[::1]:7897");

        let (w, s, k) = parse_windows_proxy_server(
            "http=proxy.corp.local:8080;https=10.0.0.2:8443;socks=[::1]:1080",
        )
        .unwrap();
        assert_eq!(w.host, "proxy.corp.local");
        assert_eq!(s.port, 8443);
        assert_eq!(k.host, "::1");
        assert_eq!(
            format_windows_proxy_server(&w, &s, &k),
            "http=proxy.corp.local:8080;https=10.0.0.2:8443;socks=[::1]:1080"
        );

        assert!(parse_windows_proxy_server("http=127.0.0.1:8080;ftp=127.0.0.1:2121").is_err());
        assert!(parse_windows_proxy_server("::1:7897").is_err());

        let win_bypass = crate::domain::translate_windows_bypass_entries(&[
            "localhost".into(),
            "127.0.0.1".into(),
            "::1".into(),
            "192.168.0.0/16".into(),
            "10.0.0.0/8".into(),
            "172.16.0.0/12".into(),
            "*.local".into(),
            "<local>".into(),
        ])
        .unwrap();
        let formatted = format_bypass(&win_bypass, ';');
        assert!(!formatted.contains('/'));
        assert!(formatted.contains("[::1]"));
        assert_eq!(parse_bypass(&formatted, ';'), win_bypass);
    }

    #[test]
    fn linux_gsettings_and_kde_helpers_handle_empty_and_reject_unsupported_modes() {
        assert_eq!(format_gsettings_bypass(&[]), "[]");
        assert_eq!(
            format_gsettings_bypass(&["localhost".into(), "127.0.0.1".into()]),
            "['localhost', '127.0.0.1']"
        );
        assert_eq!(format_gsettings_string(""), "''");
        assert_eq!(
            format_gsettings_string("http://127.0.0.1:7897/a'b.pac"),
            r"'http://127.0.0.1:7897/a\'b.pac'"
        );
        assert_eq!(parse_bypass("@as []", ','), Vec::<String>::new());
        assert_eq!(
            parse_bypass("@as ['localhost', '127.0.0.1']", ','),
            vec!["localhost", "127.0.0.1"]
        );
        assert_eq!(
            parse_bypass("localhost;127.0.0.1;<local>", ';'),
            vec!["localhost", "127.0.0.1", "<local>"]
        );
        assert!(is_kde_desktop("KDE"));
        assert!(is_kde_desktop("plasma:KDE"));
        assert!(!is_kde_desktop("ubuntu:GNOME"));
        assert_eq!(parse_kde_proxy_mode("0").unwrap(), (false, false));
        assert_eq!(parse_kde_proxy_mode("1").unwrap(), (true, false));
        assert_eq!(parse_kde_proxy_mode("2").unwrap(), (false, true));
        assert!(parse_kde_proxy_mode("3").is_err());
        assert!(parse_kde_proxy_mode("4").is_err());
        assert_eq!(parse_gnome_proxy_mode("none").unwrap(), (false, false));
        assert_eq!(parse_gnome_proxy_mode("manual").unwrap(), (true, false));
        assert_eq!(parse_gnome_proxy_mode("auto").unwrap(), (false, true));
        assert!(parse_gnome_proxy_mode("wpad").is_err());
        assert_eq!(
            parse_kde_proxy_entry("http://127.0.0.1 7897").unwrap(),
            ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 7897
            }
        );
        assert_eq!(parse_kde_proxy_entry("").unwrap(), empty_endpoint());
    }

    #[test]
    fn missing_recovery_returns_not_found_and_restore_snapshot_does_not_resurrect_wpad() {
        let dir = TempDir::new("notfound-wpad");
        let original = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                },
                secure_web: ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                },
                socks: ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: Vec::new(),
            },
            auto_detect: Some(true),
            linux_backend: None,
        };
        let mut proxy = DesktopSystemProxy::new(
            FakeBackend::with_snapshot(original),
            dir.0.join("recovery.json"),
        );
        assert_eq!(
            proxy.recover_pending().unwrap_err().code,
            ErrorCode::NotFound
        );

        let services = proxy.list_network_services().unwrap();
        let active_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        let (_, active_state) = proxy
            .configure_with_snapshot(&services, &active_target)
            .unwrap();
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(false)
        );

        // Mid-session restore_snapshot must keep WPAD off while Verge still owns system proxy.
        proxy.restore_snapshot(&active_state).unwrap();
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(false)
        );

        // Final disable restores original WPAD=true from recovery.json.
        proxy.disable(&services).unwrap();
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(true)
        );
    }

    #[test]
    fn owned_recovery_restores_matching_proxy_and_never_overwrites_user_new_config() {
        let dir = TempDir::new("owned-recovery");
        let recovery_path = dir.0.join("recovery.json");
        let original = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "10.0.0.1".into(),
                        port: 8080,
                    },
                },
                secure_web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "10.0.0.1".into(),
                        port: 8080,
                    },
                },
                socks: ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec!["corp.local".into()],
            },
            auto_detect: Some(true),
            linux_backend: None,
        };
        let verge_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };

        // 1. Matching owner + matching live OS proxy restores original settings.
        let mut proxy = DesktopSystemProxy::new(
            FakeBackend::with_snapshot(original.clone()),
            &recovery_path,
        )
        .with_owner_id("daemon-1");
        let services = proxy.list_network_services().unwrap();
        proxy.configure(&services, &verge_target).unwrap();
        let outcome = proxy
            .recover_pending_if_owned(Some("daemon-1"), Some(&verge_target))
            .unwrap();
        assert!(matches!(outcome, OwnedRecoveryOutcome::Restored(_)));
        assert!(!recovery_path.exists());
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().service,
            original.service
        );
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().auto_detect,
            Some(true)
        );

        // 2. User changes OS proxy to a brand-new config: owned recovery must NOT overwrite it,
        // and must clean up the stale recovery record.
        proxy.configure(&services, &verge_target).unwrap();
        let user_new = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "192.168.10.5".into(),
                        port: 3128,
                    },
                },
                secure_web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint {
                        host: "192.168.10.5".into(),
                        port: 3128,
                    },
                },
                socks: ProxyProtocolState {
                    enabled: false,
                    endpoint: empty_endpoint(),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec!["intranet.local".into()],
            },
            auto_detect: Some(false),
            linux_backend: None,
        };
        proxy.backend.snapshot = Some(user_new.clone());
        let outcome = proxy
            .recover_pending_if_owned(Some("daemon-1"), Some(&verge_target))
            .unwrap();
        assert!(matches!(
            outcome,
            OwnedRecoveryOutcome::SkippedUserModified(_)
        ));
        assert!(!recovery_path.exists());
        assert_eq!(
            proxy.backend.snapshot.as_ref().unwrap().service,
            user_new.service
        );

        // 3. A newer daemon instance ("daemon-2") has already taken over recovery.json:
        // stale watcher for "daemon-1" must touch neither OS proxy nor recovery.json.
        let mut daemon2 = DesktopSystemProxy::new(
            FakeBackend::with_snapshot(user_new.clone()),
            &recovery_path,
        )
        .with_owner_id("daemon-2");
        let daemon2_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7899).unwrap(),
            bypass: vec!["localhost".into()],
        };
        daemon2.configure(&services, &daemon2_target).unwrap();
        let outcome = daemon2
            .recover_pending_if_owned(Some("daemon-1"), Some(&verge_target))
            .unwrap();
        assert_eq!(outcome, OwnedRecoveryOutcome::OwnedByAnotherInstance);
        assert!(recovery_path.is_file());
        assert!(daemon2_target.matches(&daemon2.state(&services).unwrap()));

        // 4. Startup stale recovery (expected_owner = None) still checks applied_target so
        // a user change after a hard power cut is also preserved.
        daemon2.backend.snapshot = Some(user_new.clone());
        let after_startup = daemon2.recover_stale_on_startup().unwrap();
        assert_eq!(after_startup.services[0], user_new.service);
        assert!(!recovery_path.exists());
    }
}
