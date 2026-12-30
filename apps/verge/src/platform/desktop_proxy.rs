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
/// (WPAD) and lossless Linux GNOME/KDE raw snapshots so settings round-trip
/// cleanly across enable/disable/recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DesktopServiceSnapshot {
    pub service: SystemProxyServiceState,
    pub auto_detect: Option<bool>,
    /// Originating Linux desktop proxy backend (`"gnome"` or `"kde"`) so
    /// crash recovery restores into the exact backend that was snapshotted.
    pub linux_backend: Option<String>,
    /// Lossless native Linux snapshot (GNOME raw values + explicit override
    /// flags, or KDE raw keys + original file presence).
    pub linux_snapshot: Option<LinuxProxySnapshot>,
}

/// Raw GNOME GSettings key snapshot preserving the exact GVariant literal
/// (including empty host with GNOME's default HTTP port `8080`) and whether
/// the key had an explicit dconf override (`Some(true)`), inherited the schema
/// default (`Some(false)` -> `gsettings reset`), or could not be probed
/// (`None` when `dconf` CLI is unavailable -> `gsettings set`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GnomeKeySnapshot {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
}

/// Lossless snapshot of all GNOME `org.gnome.system.proxy` keys managed by Verge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct GnomeProxySnapshot {
    pub mode: GnomeKeySnapshot,
    pub ignore_hosts: GnomeKeySnapshot,
    pub autoconfig_url: GnomeKeySnapshot,
    pub http_host: GnomeKeySnapshot,
    pub http_port: GnomeKeySnapshot,
    pub https_host: GnomeKeySnapshot,
    pub https_port: GnomeKeySnapshot,
    pub socks_host: GnomeKeySnapshot,
    pub socks_port: GnomeKeySnapshot,
}

/// Lossless snapshot of KDE `kioslaverc` `[Proxy Settings]` preserving original
/// file existence, missing keys (`None` -> `--delete` on restore), and exact raw
/// values (`Some(raw)` -> written back verbatim).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KdeProxySnapshot {
    pub file_existed: bool,
    pub proxy_type: Option<String>,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub no_proxy_for: Option<String>,
    pub proxy_config_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed_exception: Option<String>,
}

/// Native Linux desktop proxy raw snapshot attached to recovery records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub(crate) enum LinuxProxySnapshot {
    Gnome(GnomeProxySnapshot),
    Kde(KdeProxySnapshot),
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
    linux_snapshot: Option<LinuxProxySnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applied_target: Option<SystemProxyTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applied_linux: Option<LinuxProxySnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_target: Option<SystemProxyTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_linux: Option<LinuxProxySnapshot>,
}

// The watcher can outlive the daemon and cannot update its settings store.
pub(crate) fn proxy_resume_block_path(recovery_path: &Path) -> PathBuf {
    recovery_path.with_extension("resume-blocked")
}

fn recovery_lock_path(recovery_path: &Path) -> PathBuf {
    recovery_path.with_extension("lock")
}

/// Cross-thread and cross-process exclusive lock stored alongside the recovery
/// file (in v2 `runtime/system-proxy-recovery.lock`) so daemon operations,
/// signal handlers, and the `--proxy-watch` helper never race when reading,
/// writing, or restoring OS proxy settings.
struct RecoveryFileLock {
    _file: fs::File,
}

impl RecoveryFileLock {
    fn acquire(recovery_path: &Path) -> Result<Self, AppError> {
        use fs2::FileExt as _;
        let lock_path = recovery_lock_path(recovery_path);
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                platform_error(format!("failed to create recovery lock dir: {error}"))
            })?;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|error| {
                platform_error(format!("failed to open proxy recovery lock: {error}"))
            })?;
        file.lock_exclusive()
            .map_err(|error| platform_error(format!("failed to lock proxy recovery: {error}")))?;
        Ok(Self { _file: file })
    }
}

fn write_desktop_recovery(path: &Path, record: &DesktopRecoveryRecord) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| platform_error(format!("failed to create recovery dir: {error}")))?;
    }
    let payload = serde_json::to_vec_pretty(record)
        .map_err(|error| platform_error(format!("failed to encode proxy recovery: {error}")))?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, &payload)
        .map_err(|error| platform_error(format!("failed to write proxy recovery: {error}")))?;
    if let Err(error) = super::atomic_replace_file(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(platform_error(format!(
            "failed to commit proxy recovery: {error}"
        )));
    }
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
    serde_json::from_slice(&bytes).map_err(|error| {
        platform_error(crate::config::format_serde_json_error(
            "system-proxy-recovery.json",
            &error,
        ))
    })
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
        linux_native::write_linux_proxy(snapshot)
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
            linux_snapshot: None,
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

    #[cfg(any(target_os = "windows", target_os = "linux", test))]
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
        let snap = self
            .backend
            .read_service(&service_name, linux_backend_hint)?;
        Ok(DesktopRecoveryRecord {
            state: SystemProxyState {
                services: vec![snap.service],
                recovery_pending: self.recovery_pending(),
            },
            windows_auto_detect: snap.auto_detect,
            linux_backend: snap.linux_backend,
            linux_snapshot: snap.linux_snapshot,
            owner_id: None,
            applied_target: None,
            applied_linux: None,
            pending_target: None,
            pending_linux: None,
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

        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        let previous = self.read_record(services, None)?;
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
            linux_snapshot: None,
        };

        let updated = self.apply_recorded(&previous, desired_snapshot, effective_target)?;
        Ok((previous.state, updated))
    }

    // Called under RecoveryFileLock. Keep the original snapshot across rewrites,
    // and journal both sides of the native write until readback has succeeded.
    fn apply_recorded(
        &mut self,
        previous: &DesktopRecoveryRecord,
        mut desired: DesktopServiceSnapshot,
        target: SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        let prior = if self
            .recovery_path
            .try_exists()
            .map_err(super::storage_error)?
        {
            Some(read_desktop_recovery(&self.recovery_path)?)
        } else {
            None
        };
        let mut saved = prior.as_ref().unwrap_or(previous).clone();
        if saved.linux_backend != previous.linux_backend {
            return Err(platform_error(
                "desktop proxy backend changed during ownership",
            ));
        }
        saved.merge_linux_changes(previous);
        saved.owner_id = self.owner_id.clone();
        saved.applied_linux = previous.linux_snapshot.clone();
        saved.pending_target = Some(target.clone());
        #[cfg(any(target_os = "linux", test))]
        if let (Some(raw), Some(before)) =
            (&previous.linux_snapshot, previous.state.services.first())
        {
            saved.pending_linux = Some(linux_backend::planned_snapshot(
                raw,
                before,
                &desired.service,
            ));
        }
        desired.linux_snapshot.clone_from(&saved.pending_linux);
        write_desktop_recovery(&self.recovery_path, &saved)?;

        let result = (|| {
            self.backend.write_service(&desired)?;
            let updated = self.read_record(
                std::slice::from_ref(&desired.service.service),
                previous.linux_backend.as_deref(),
            )?;
            if !target.matches(&updated.state) {
                return Err(platform_error(
                    "system proxy did not match the requested configuration after applying it",
                ));
            }
            saved.applied_target = saved.pending_target.take();
            saved.applied_linux = updated.linux_snapshot;
            saved.pending_linux = None;
            write_desktop_recovery(&self.recovery_path, &saved)?;
            if previous.linux_backend.is_some() && prior.is_none() {
                let block = proxy_resume_block_path(&self.recovery_path);
                if block.try_exists().map_err(super::storage_error)? {
                    remove_recovery(&block)?;
                }
            }
            Ok(updated.state)
        })();

        result.map_err(|cause| {
            let rollback = self
                .restore_record_and_verify(previous)
                .and_then(|()| match prior {
                    Some(record) => write_desktop_recovery(&self.recovery_path, &record),
                    None => remove_recovery(&self.recovery_path),
                });
            match rollback {
                Ok(()) => cause,
                Err(error) => platform_error(format!("{cause}; rollback also failed: {error}")),
            }
        })
    }

    pub fn disable(&mut self, services: &[String]) -> Result<SystemProxyState, AppError> {
        if self.read_only {
            return Err(crate::identity::dev_restriction());
        }
        validate_services(services)?;
        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        if self.recovery_path.is_file() {
            let owner_id = self.owner_id.clone();
            return match self.recover_pending_if_owned_locked(owner_id.as_deref(), None)? {
                OwnedRecoveryOutcome::Restored(state)
                | OwnedRecoveryOutcome::SkippedUserModified(state) => Ok(state),
                OwnedRecoveryOutcome::OwnedByAnotherInstance
                | OwnedRecoveryOutcome::NoPendingRecord => self.state(services),
            };
        }
        let current = self.read_record(services, None)?;
        if current.state.services.iter().all(|svc| {
            !svc.web.enabled
                && !svc.secure_web.enabled
                && !svc.socks.enabled
                && !svc.auto_proxy.enabled
        }) {
            return Ok(current.state);
        }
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
            linux_backend: current.linux_backend.clone(),
            linux_snapshot: None,
        };
        self.backend.write_service(&disabled)?;
        let state = self
            .read_record(services, current.linux_backend.as_deref())?
            .state;
        if state.services.iter().any(|svc| {
            svc.web.enabled || svc.secure_web.enabled || svc.socks.enabled || svc.auto_proxy.enabled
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
        if !self.recovery_path.is_file() && !recovery_lock_path(&self.recovery_path).is_file() {
            return Err(AppError::new(
                crate::domain::ErrorCode::NotFound,
                "no pending system proxy recovery record",
            ));
        }
        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        let mut saved = read_desktop_recovery(&self.recovery_path)?;
        if saved.applied_linux.is_some()
            && let Some(service) = saved.state.services.first()
        {
            let live = self.read_record(
                std::slice::from_ref(&service.service),
                saved.linux_backend.as_deref(),
            )?;
            saved.merge_linux_changes(&live);
        }
        self.restore_record_and_verify(&saved)?;
        remove_recovery(&self.recovery_path)?;
        let services: Vec<String> = saved
            .state
            .services
            .iter()
            .map(|service| service.service.clone())
            .collect();
        self.read_record(&services, saved.linux_backend.as_deref())
            .map(|record| record.state)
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
        if !self.recovery_path.is_file() && !recovery_lock_path(&self.recovery_path).is_file() {
            return Ok(OwnedRecoveryOutcome::NoPendingRecord);
        }
        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        self.recover_pending_if_owned_locked(expected_owner, expected_target)
    }

    fn recover_pending_if_owned_locked(
        &mut self,
        expected_owner: Option<&str>,
        expected_target: Option<&SystemProxyTarget>,
    ) -> Result<OwnedRecoveryOutcome, AppError> {
        let mut saved = match read_desktop_recovery(&self.recovery_path) {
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

        // A queued watcher message may refer to a previous mode. The record
        // under the lock is authoritative once the transaction has committed.
        let applied = saved.applied_target.as_ref().or(expected_target);
        let target_matches = applied
            .into_iter()
            .chain(saved.pending_target.as_ref())
            .any(|target| {
                let mut expected = normalize_target_for_match(target);
                // On Linux the native snapshot preserves a user-edited bypass list.
                // It does not transfer ownership of our still-active local endpoint.
                if saved.applied_linux.is_some()
                    && let SystemProxyTarget::Manual { bypass, .. } = &mut expected
                    && let [service] = current.state.services.as_slice()
                {
                    bypass.clone_from(&service.bypass);
                }
                expected.matches(&current.state)
            });
        let interrupted_write = saved.merge_linux_changes(&current);
        if (saved.applied_target.is_some()
            || expected_target.is_some()
            || saved.pending_target.is_some())
            && !target_matches
            && !interrupted_write
        {
            if saved.linux_backend.is_some() {
                fs::write(proxy_resume_block_path(&self.recovery_path), [])
                    .map_err(super::storage_error)?;
            }
            remove_recovery(&self.recovery_path)?;
            let mut state = current.state;
            state.recovery_pending = false;
            return Ok(OwnedRecoveryOutcome::SkippedUserModified(state));
        }

        if saved.applied_linux.is_some() {
            // A failed restore can also leave a mix of values. A retry should
            // finish that restore instead of treating it as a user takeover.
            saved.applied_linux = current.linux_snapshot;
            saved.pending_linux.clone_from(&saved.linux_snapshot);
            saved.pending_target = None;
            write_desktop_recovery(&self.recovery_path, &saved)?;
        }
        self.restore_record_and_verify(&saved)?;
        remove_recovery(&self.recovery_path)?;
        let restored = self
            .read_record(&services, saved.linux_backend.as_deref())?
            .state;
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
        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        // Preserve the current live WPAD/backend flags rather than reading the
        // initial pre-Verge recovery record, so mid-session settings-save rollbacks
        // never resurrect WPAD while Verge still owns system proxy.
        let live = self.read_record(std::slice::from_ref(&target.service), None)?;
        let desired = DesktopServiceSnapshot {
            service: target.clone(),
            auto_detect: live.windows_auto_detect,
            linux_backend: live.linux_backend.clone(),
            linux_snapshot: None,
        };
        if self.recovery_pending()
            && let Some(restored) = infer_target_from_service(target)
        {
            self.apply_recorded(&live, desired, restored)?;
        } else {
            self.backend.write_service(&desired)?;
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
            linux_snapshot: saved.linux_snapshot.clone(),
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
        let _lock = RecoveryFileLock::acquire(&self.recovery_path)?;
        let current = self.read_record(services, None)?;
        let Some(mut service) = current.state.services.first().cloned() else {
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
            let desired = DesktopServiceSnapshot {
                service,
                auto_detect: current.windows_auto_detect,
                linux_backend: current.linux_backend.clone(),
                linux_snapshot: None,
            };
            if self.recovery_pending()
                && let Some(target) = infer_target_from_service(&desired.service)
            {
                self.apply_recorded(&current, desired, target)?;
            } else {
                self.backend.write_service(&desired)?;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinuxDesktopBackend {
    Gnome,
    Kde,
}

#[cfg(any(target_os = "linux", test))]
impl LinuxDesktopBackend {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Gnome => "gnome",
            Self::Kde => "kde",
        }
    }

    pub(crate) fn from_hint(raw: &str) -> Result<Self, AppError> {
        match raw.trim() {
            "gnome" => Ok(Self::Gnome),
            "kde" => Ok(Self::Kde),
            other => Err(platform_error(format!(
                "unsupported Linux desktop proxy backend '{other}'"
            ))),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Default)]
pub(crate) struct LinuxDesktopEnv {
    pub xdg_current_desktop: Option<String>,
    pub xdg_session_desktop: Option<String>,
    pub desktop_session: Option<String>,
    pub kde_full_session: Option<String>,
    pub kde_session_version: Option<String>,
    pub gnome_desktop_session_id: Option<String>,
}

#[cfg(any(target_os = "linux", test))]
impl LinuxDesktopEnv {
    #[cfg(target_os = "linux")]
    pub(crate) fn from_process() -> Self {
        let get = |key: &str| {
            std::env::var(key)
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        Self {
            xdg_current_desktop: get("XDG_CURRENT_DESKTOP"),
            xdg_session_desktop: get("XDG_SESSION_DESKTOP"),
            desktop_session: get("DESKTOP_SESSION"),
            kde_full_session: get("KDE_FULL_SESSION"),
            kde_session_version: get("KDE_SESSION_VERSION"),
            gnome_desktop_session_id: get("GNOME_DESKTOP_SESSION_ID"),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn match_desktop_token(raw: &str) -> Option<LinuxDesktopBackend> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let token = trimmed.rsplit('/').next().unwrap_or(trimmed).trim();
    match token.to_ascii_lowercase().as_str() {
        "kde" | "plasma" | "plasmawayland" | "plasmax11" | "kde-plasma" | "plasma5" | "plasma6" => {
            Some(LinuxDesktopBackend::Kde)
        }
        "gnome" | "gnome-xorg" | "gnome-wayland" | "gnome-classic" | "gnome-flashback"
        | "ubuntu" | "ubuntu-xorg" | "ubuntu-wayland" | "x-cinnamon" | "cinnamon" | "unity"
        | "pantheon" | "budgie" | "budgie-desktop" | "pop" => Some(LinuxDesktopBackend::Gnome),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn detect_linux_desktop_from_env(
    env: &LinuxDesktopEnv,
) -> Result<LinuxDesktopBackend, String> {
    if let Some(current) = env
        .xdg_current_desktop
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if current
            .split(':')
            .any(|seg| match_desktop_token(seg) == Some(LinuxDesktopBackend::Kde))
        {
            return Ok(LinuxDesktopBackend::Kde);
        }
        if current
            .split(':')
            .any(|seg| match_desktop_token(seg) == Some(LinuxDesktopBackend::Gnome))
        {
            return Ok(LinuxDesktopBackend::Gnome);
        }
        return Err(format!(
            "Linux system proxy is only supported on GNOME and KDE desktops (detected XDG_CURRENT_DESKTOP='{current}')"
        ));
    }
    if let Some(session) = env
        .xdg_session_desktop
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return match_desktop_token(session).ok_or_else(|| {
            format!(
                "Linux system proxy is only supported on GNOME and KDE desktops (detected XDG_SESSION_DESKTOP='{session}')"
            )
        });
    }
    if let Some(session) = env
        .desktop_session
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return match_desktop_token(session).ok_or_else(|| {
            format!(
                "Linux system proxy is only supported on GNOME and KDE desktops (detected DESKTOP_SESSION='{session}')"
            )
        });
    }
    let kde_full = env
        .kde_full_session
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("true") || v.trim() == "1");
    let kde_ver = env
        .kde_session_version
        .as_deref()
        .is_some_and(|v| !v.trim().is_empty());
    if kde_full || kde_ver {
        return Ok(LinuxDesktopBackend::Kde);
    }
    if env
        .gnome_desktop_session_id
        .as_deref()
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Ok(LinuxDesktopBackend::Gnome);
    }
    Err(
        "Linux system proxy is only supported on GNOME and KDE desktops (no supported desktop environment detected)"
            .into(),
    )
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn evaluate_linux_proxy_support(
    env: &LinuxDesktopEnv,
    probe_gnome: impl FnOnce() -> Result<(), String>,
    probe_kde: impl FnOnce() -> Result<(), String>,
) -> super::SystemProxySupport {
    match detect_linux_desktop_from_env(env) {
        Err(reason) => super::SystemProxySupport {
            supported: false,
            backend: None,
            reason: Some(reason),
        },
        Ok(LinuxDesktopBackend::Gnome) => match probe_gnome() {
            Ok(()) => super::SystemProxySupport {
                supported: true,
                backend: Some(LinuxDesktopBackend::Gnome.as_str()),
                reason: None,
            },
            Err(reason) => super::SystemProxySupport {
                supported: false,
                backend: None,
                reason: Some(reason),
            },
        },
        Ok(LinuxDesktopBackend::Kde) => match probe_kde() {
            Ok(()) => super::SystemProxySupport {
                supported: true,
                backend: Some(LinuxDesktopBackend::Kde.as_str()),
                reason: None,
            },
            Err(reason) => super::SystemProxySupport {
                supported: false,
                backend: None,
                reason: Some(reason),
            },
        },
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_system_proxy_support() -> super::SystemProxySupport {
    let env = LinuxDesktopEnv::from_process();
    evaluate_linux_proxy_support(
        &env,
        linux_native::probe_gnome_backend,
        linux_native::probe_kde_backend,
    )
}

#[cfg(test)]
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
        .or_else(|| trimmed.strip_prefix("socks5://"))
        .or_else(|| trimmed.strip_prefix("socks4://"))
        .or_else(|| trimmed.strip_prefix("socks://"))
        .unwrap_or(trimmed);
    if let Some((host, port_str)) = stripped.split_once(' ') {
        let host = host.trim().trim_matches(['[', ']', '\'']);
        let port: u16 = port_str
            .trim()
            .parse()
            .map_err(|_| platform_error(format!("invalid KDE proxy port in '{trimmed}'")))?;
        return Ok(ProxyEndpoint {
            host: host.to_owned(),
            port,
        });
    }
    parse_host_port(stripped)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn kde_config_has_no_entries(content: &str) -> bool {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "[Proxy Settings]" {
            continue;
        }
        return false;
    }
    true
}

fn gvariant_values_equal(expected: &str, actual: &str) -> bool {
    fn norm(s: &str) -> &str {
        let t = s.trim();
        if t == "@as []" || t == "[]" { "[]" } else { t }
    }
    norm(expected) == norm(actual)
}

fn gnome_key_matches(expected: &GnomeKeySnapshot, actual: &GnomeKeySnapshot) -> bool {
    if !gvariant_values_equal(&expected.value, &actual.value) {
        return false;
    }
    match (expected.explicit, actual.explicit) {
        (Some(exp), Some(act)) => exp == act,
        _ => true,
    }
}

impl DesktopRecoveryRecord {
    /// Carry user edits into the original snapshot, including edits made before
    /// another Verge write. A partial write may contain any mix of old and new
    /// keys, but a third value cannot establish ownership of a changed proxy.
    fn merge_linux_changes(&mut self, current: &Self) -> bool {
        let (Some(original), Some(applied), Some(live)) = (
            self.linux_snapshot.as_mut(),
            self.applied_linux.as_ref(),
            current.linux_snapshot.as_ref(),
        ) else {
            return false;
        };
        let pending = self.pending_linux.as_ref();
        let mut interrupted = pending.is_some();
        macro_rules! merge_keys {
            ($original:ident, $applied:ident, $pending:ident, $live:ident, $matches:path, $($field:ident),+) => {
                $(if !$matches(&$applied.$field, &$live.$field)
                    && !$matches(&$pending.$field, &$live.$field)
                {
                    $original.$field.clone_from(&$live.$field);
                    interrupted = false;
                })+
            };
        }
        use LinuxProxySnapshot::{Gnome, Kde};
        match (original, applied, pending.unwrap_or(applied), live) {
            (Gnome(old), Gnome(before), Gnome(after), Gnome(now)) => {
                merge_keys!(
                    old,
                    before,
                    after,
                    now,
                    gnome_key_matches,
                    mode,
                    ignore_hosts,
                    autoconfig_url,
                    http_host,
                    http_port,
                    https_host,
                    https_port,
                    socks_host,
                    socks_port
                );
            }
            (Kde(old), Kde(before), Kde(after), Kde(now)) => {
                merge_keys!(
                    old,
                    before,
                    after,
                    now,
                    PartialEq::eq,
                    proxy_type,
                    http_proxy,
                    https_proxy,
                    socks_proxy,
                    no_proxy_for,
                    proxy_config_script,
                    reversed_exception
                );
            }
            _ => return false,
        }
        interrupted
    }
}

fn linux_snapshots_match(expected: &LinuxProxySnapshot, actual: &LinuxProxySnapshot) -> bool {
    match (expected, actual) {
        (LinuxProxySnapshot::Gnome(exp), LinuxProxySnapshot::Gnome(act)) => {
            gnome_key_matches(&exp.mode, &act.mode)
                && gnome_key_matches(&exp.ignore_hosts, &act.ignore_hosts)
                && gnome_key_matches(&exp.autoconfig_url, &act.autoconfig_url)
                && gnome_key_matches(&exp.http_host, &act.http_host)
                && gnome_key_matches(&exp.http_port, &act.http_port)
                && gnome_key_matches(&exp.https_host, &act.https_host)
                && gnome_key_matches(&exp.https_port, &act.https_port)
                && gnome_key_matches(&exp.socks_host, &act.socks_host)
                && gnome_key_matches(&exp.socks_port, &act.socks_port)
        }
        (LinuxProxySnapshot::Kde(exp), LinuxProxySnapshot::Kde(act)) => {
            exp.proxy_type == act.proxy_type
                && exp.http_proxy == act.http_proxy
                && exp.https_proxy == act.https_proxy
                && exp.socks_proxy == act.socks_proxy
                && exp.no_proxy_for == act.no_proxy_for
                && exp.proxy_config_script == act.proxy_config_script
                && exp.reversed_exception == act.reversed_exception
        }
        _ => false,
    }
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
    // A native snapshot contains every managed Linux key. The normalized
    // service still describes the original values before any merged user edits.
    let matches = match (&expected.linux_snapshot, &actual.linux_snapshot) {
        (Some(exp_linux), Some(act_linux)) => linux_snapshots_match(exp_linux, act_linux),
        (Some(_), None) => false,
        (None, _) => manual_ok && pac_ok && bypass_ok,
    };
    if matches && auto_detect_ok {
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
            linux_snapshot: None,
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

#[cfg(any(target_os = "linux", test))]
mod linux_backend {
    use super::*;

    pub const GNOME_PROXY_SCHEMA: &str = "org.gnome.system.proxy";

    pub trait GnomeStore {
        fn gsettings_get(&mut self, schema: &str, key: &str) -> Result<String, AppError>;
        fn gsettings_set(&mut self, schema: &str, key: &str, value: &str) -> Result<(), AppError>;
        fn gsettings_reset(&mut self, schema: &str, key: &str) -> Result<(), AppError>;
        /// Returns `Some(true)` if explicitly set in dconf, `Some(false)` if unset
        /// (inheriting schema default), or `None` if `dconf` probing is unavailable.
        fn dconf_is_set(&mut self, path: &str) -> Option<bool>;
    }

    pub trait KdeStore {
        fn config_path(&self) -> Result<PathBuf, AppError>;
        fn ensure_tools(&self) -> Result<(), AppError>;
        fn read_key(&mut self, config: &Path, key: &str) -> Result<Option<String>, AppError>;
        fn write_key(&mut self, config: &Path, key: &str, value: &str) -> Result<(), AppError>;
        fn delete_key(&mut self, config: &Path, key: &str) -> Result<(), AppError>;
    }

    pub fn strip_gvariant_quotes(raw: &str) -> String {
        let trimmed = raw.trim();
        let inner = trimmed
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .unwrap_or(trimmed);
        inner.replace(r"\'", "'").replace(r"\\", r"\")
    }

    fn read_gnome_key(
        store: &mut impl GnomeStore,
        schema: &str,
        key: &str,
        dconf_path: &str,
    ) -> Result<GnomeKeySnapshot, AppError> {
        let value = store.gsettings_get(schema, key)?;
        let explicit = store.dconf_is_set(dconf_path);
        Ok(GnomeKeySnapshot { value, explicit })
    }

    fn restore_gnome_key(
        store: &mut impl GnomeStore,
        schema: &str,
        key: &str,
        snap: &GnomeKeySnapshot,
    ) -> Result<(), AppError> {
        if snap.explicit == Some(false) {
            return store.gsettings_reset(schema, key);
        }
        let value = if key == "ignore-hosts" && snap.value.trim() == "@as []" {
            "[]"
        } else {
            snap.value.as_str()
        };
        store.gsettings_set(schema, key, value)
    }

    fn parse_gnome_endpoint(
        host_key: &GnomeKeySnapshot,
        port_key: &GnomeKeySnapshot,
    ) -> ProxyEndpoint {
        let host = strip_gvariant_quotes(&host_key.value);
        let port = port_key.value.trim().parse::<u16>().unwrap_or(0);
        // Preserve raw host & port (including GNOME's empty host + default HTTP port 8080)
        // so readback, PAC switches, and recovery never clobber port 8080 to 0.
        ProxyEndpoint { host, port }
    }

    pub fn read_gnome(
        store: &mut impl GnomeStore,
        service: &str,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        let mode = read_gnome_key(store, GNOME_PROXY_SCHEMA, "mode", "/system/proxy/mode")?;
        let mode_str = strip_gvariant_quotes(&mode.value);
        let (manual_enabled, auto_enabled) = parse_gnome_proxy_mode(&mode_str)?;

        let http_host = read_gnome_key(
            store,
            "org.gnome.system.proxy.http",
            "host",
            "/system/proxy/http/host",
        )?;
        let http_port = read_gnome_key(
            store,
            "org.gnome.system.proxy.http",
            "port",
            "/system/proxy/http/port",
        )?;
        let https_host = read_gnome_key(
            store,
            "org.gnome.system.proxy.https",
            "host",
            "/system/proxy/https/host",
        )?;
        let https_port = read_gnome_key(
            store,
            "org.gnome.system.proxy.https",
            "port",
            "/system/proxy/https/port",
        )?;
        let socks_host = read_gnome_key(
            store,
            "org.gnome.system.proxy.socks",
            "host",
            "/system/proxy/socks/host",
        )?;
        let socks_port = read_gnome_key(
            store,
            "org.gnome.system.proxy.socks",
            "port",
            "/system/proxy/socks/port",
        )?;
        let ignore_hosts = read_gnome_key(
            store,
            GNOME_PROXY_SCHEMA,
            "ignore-hosts",
            "/system/proxy/ignore-hosts",
        )?;
        let autoconfig_url = read_gnome_key(
            store,
            GNOME_PROXY_SCHEMA,
            "autoconfig-url",
            "/system/proxy/autoconfig-url",
        )?;

        let web_ep = parse_gnome_endpoint(&http_host, &http_port);
        let secure_ep = parse_gnome_endpoint(&https_host, &https_port);
        let socks_ep = parse_gnome_endpoint(&socks_host, &socks_port);
        let auto_url_str = strip_gvariant_quotes(&autoconfig_url.value);
        let auto_url = (!auto_url_str.is_empty()).then_some(auto_url_str);
        let bypass = parse_bypass(&ignore_hosts.value, ',');

        let raw = GnomeProxySnapshot {
            mode,
            ignore_hosts,
            autoconfig_url,
            http_host,
            http_port,
            https_host,
            https_port,
            socks_host,
            socks_port,
        };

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
                    enabled: auto_enabled && auto_url.is_some(),
                    url: auto_url,
                },
                bypass,
            },
            auto_detect: None,
            linux_backend: Some(LinuxDesktopBackend::Gnome.as_str().to_owned()),
            linux_snapshot: Some(LinuxProxySnapshot::Gnome(raw)),
        })
    }

    // Generate the very same raw keys we will write, so recovery can recognize
    // a crash between two gsettings/kwriteconfig calls. Keep inactive keys intact.
    pub(super) fn planned_snapshot(
        original: &LinuxProxySnapshot,
        before: &SystemProxyServiceState,
        state: &SystemProxyServiceState,
    ) -> LinuxProxySnapshot {
        // A settings-save rollback may also need to put back inactive values.
        let pac = state.auto_proxy.enabled;
        let write_url = pac || state.auto_proxy.url != before.auto_proxy.url;
        let write_manual = !pac
            || state.web.endpoint != before.web.endpoint
            || state.secure_web.endpoint != before.secure_web.endpoint
            || state.socks.endpoint != before.socks.endpoint
            || state.bypass != before.bypass;
        let mut next = original.clone();
        match &mut next {
            LinuxProxySnapshot::Gnome(raw) => {
                let set = |value| GnomeKeySnapshot {
                    value,
                    explicit: Some(true),
                };
                raw.mode = set(if pac { "'auto'" } else { "'manual'" }.into());
                if write_url {
                    raw.autoconfig_url = set(format_gsettings_string(
                        state.auto_proxy.url.as_deref().unwrap_or_default(),
                    ));
                }
                if write_manual {
                    raw.ignore_hosts = set(format_gsettings_bypass(&state.bypass));
                    for (host, port, endpoint) in [
                        (&mut raw.http_host, &mut raw.http_port, &state.web.endpoint),
                        (
                            &mut raw.https_host,
                            &mut raw.https_port,
                            &state.secure_web.endpoint,
                        ),
                        (
                            &mut raw.socks_host,
                            &mut raw.socks_port,
                            &state.socks.endpoint,
                        ),
                    ] {
                        *host = set(format_gsettings_string(&endpoint.host));
                        *port = set(endpoint.port.to_string());
                    }
                }
            }
            LinuxProxySnapshot::Kde(raw) => {
                raw.file_existed = true;
                raw.proxy_type = Some(if pac { "2" } else { "1" }.into());
                if write_url {
                    raw.proxy_config_script.clone_from(&state.auto_proxy.url);
                }
                if write_manual {
                    raw.http_proxy = Some(format_kde_proxy("http", &state.web.endpoint));
                    raw.https_proxy = Some(format_kde_proxy("http", &state.secure_web.endpoint));
                    raw.socks_proxy = Some(format_kde_proxy("socks", &state.socks.endpoint));
                    raw.no_proxy_for = Some(format_bypass(&state.bypass, ','));
                    if !pac
                        && raw
                            .reversed_exception
                            .as_deref()
                            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
                    {
                        raw.reversed_exception = Some("false".into());
                    }
                }
            }
        }
        next
    }

    pub fn write_gnome(
        store: &mut impl GnomeStore,
        snapshot: &DesktopServiceSnapshot,
    ) -> Result<(), AppError> {
        if let Some(LinuxProxySnapshot::Gnome(raw)) = &snapshot.linux_snapshot {
            let restoring_none = strip_gvariant_quotes(&raw.mode.value) == "none";
            if restoring_none {
                restore_gnome_key(store, GNOME_PROXY_SCHEMA, "mode", &raw.mode)?;
            }
            restore_gnome_key(store, "org.gnome.system.proxy.http", "host", &raw.http_host)?;
            restore_gnome_key(store, "org.gnome.system.proxy.http", "port", &raw.http_port)?;
            restore_gnome_key(
                store,
                "org.gnome.system.proxy.https",
                "host",
                &raw.https_host,
            )?;
            restore_gnome_key(
                store,
                "org.gnome.system.proxy.https",
                "port",
                &raw.https_port,
            )?;
            restore_gnome_key(
                store,
                "org.gnome.system.proxy.socks",
                "host",
                &raw.socks_host,
            )?;
            restore_gnome_key(
                store,
                "org.gnome.system.proxy.socks",
                "port",
                &raw.socks_port,
            )?;
            restore_gnome_key(store, GNOME_PROXY_SCHEMA, "ignore-hosts", &raw.ignore_hosts)?;
            restore_gnome_key(
                store,
                GNOME_PROXY_SCHEMA,
                "autoconfig-url",
                &raw.autoconfig_url,
            )?;
            if !restoring_none {
                restore_gnome_key(store, GNOME_PROXY_SCHEMA, "mode", &raw.mode)?;
            }
            return Ok(());
        }

        let state = &snapshot.service;
        let manual_on = state.web.enabled || state.secure_web.enabled || state.socks.enabled;
        let auto_on = state.auto_proxy.enabled
            && state
                .auto_proxy
                .url
                .as_deref()
                .is_some_and(|u| !u.trim().is_empty());

        for (schema, ep) in [
            ("org.gnome.system.proxy.http", &state.web.endpoint),
            ("org.gnome.system.proxy.https", &state.secure_web.endpoint),
            ("org.gnome.system.proxy.socks", &state.socks.endpoint),
        ] {
            let host = format_gsettings_string(&ep.host);
            let port = ep.port.to_string();
            store.gsettings_set(schema, "host", &host)?;
            store.gsettings_set(schema, "port", &port)?;
        }

        let bypass_val = format_gsettings_bypass(&state.bypass);
        store.gsettings_set(GNOME_PROXY_SCHEMA, "ignore-hosts", &bypass_val)?;
        let auto_val = format_gsettings_string(state.auto_proxy.url.as_deref().unwrap_or(""));
        store.gsettings_set(GNOME_PROXY_SCHEMA, "autoconfig-url", &auto_val)?;

        let mode = if auto_on {
            "'auto'"
        } else if manual_on {
            "'manual'"
        } else {
            "'none'"
        };
        store.gsettings_set(GNOME_PROXY_SCHEMA, "mode", mode)?;
        Ok(())
    }

    pub fn format_kde_proxy(scheme: &str, endpoint: &ProxyEndpoint) -> String {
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

    pub fn read_kde(
        store: &mut impl KdeStore,
        service: &str,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        store.ensure_tools()?;
        let config = store.config_path()?;
        let file_existed = config.is_file();
        if !file_existed {
            let empty = ProxyProtocolState {
                enabled: false,
                endpoint: empty_endpoint(),
            };
            return Ok(DesktopServiceSnapshot {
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
                auto_detect: None,
                linux_backend: Some(LinuxDesktopBackend::Kde.as_str().to_owned()),
                linux_snapshot: Some(LinuxProxySnapshot::Kde(KdeProxySnapshot {
                    file_existed: false,
                    proxy_type: None,
                    http_proxy: None,
                    https_proxy: None,
                    socks_proxy: None,
                    no_proxy_for: None,
                    proxy_config_script: None,
                    reversed_exception: None,
                })),
            });
        }

        let proxy_type = store.read_key(&config, "ProxyType")?;
        let (manual_enabled, auto_enabled) =
            parse_kde_proxy_mode(proxy_type.as_deref().unwrap_or(""))?;
        let http_proxy = store.read_key(&config, "httpProxy")?;
        let https_proxy = store.read_key(&config, "httpsProxy")?;
        let socks_proxy = store.read_key(&config, "socksProxy")?;
        let no_proxy_for = store.read_key(&config, "NoProxyFor")?;
        let proxy_config_script = store.read_key(&config, "Proxy Config Script")?;
        let reversed_exception = store.read_key(&config, "ReversedException")?;

        let web_ep = parse_kde_proxy_entry(http_proxy.as_deref().unwrap_or(""))?;
        let secure_ep = parse_kde_proxy_entry(https_proxy.as_deref().unwrap_or(""))?;
        let socks_ep = parse_kde_proxy_entry(socks_proxy.as_deref().unwrap_or(""))?;
        let auto_url = proxy_config_script
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let bypass = parse_bypass(no_proxy_for.as_deref().unwrap_or(""), ',');

        let raw = KdeProxySnapshot {
            file_existed: true,
            proxy_type,
            http_proxy,
            https_proxy,
            socks_proxy,
            no_proxy_for,
            proxy_config_script,
            reversed_exception,
        };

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
                    enabled: auto_enabled && auto_url.is_some(),
                    url: auto_url,
                },
                bypass,
            },
            auto_detect: None,
            linux_backend: Some(LinuxDesktopBackend::Kde.as_str().to_owned()),
            linux_snapshot: Some(LinuxProxySnapshot::Kde(raw)),
        })
    }

    fn apply_kde_optional_key(
        store: &mut impl KdeStore,
        config: &Path,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), AppError> {
        match value {
            Some(raw) => store.write_key(config, key, raw),
            None => store.delete_key(config, key),
        }
    }

    pub fn write_kde(
        store: &mut impl KdeStore,
        snapshot: &DesktopServiceSnapshot,
    ) -> Result<(), AppError> {
        store.ensure_tools()?;
        let config = store.config_path()?;
        if let Some(LinuxProxySnapshot::Kde(raw)) = &snapshot.linux_snapshot {
            if !raw.file_existed && !config.is_file() {
                return Ok(());
            }
            if let Some(parent) = config.parent() {
                fs::create_dir_all(parent).map_err(platform_error)?;
            }
            let restoring_disabled = raw
                .proxy_type
                .as_deref()
                .is_none_or(|v| v.trim().is_empty() || v.trim() == "0");
            if restoring_disabled {
                apply_kde_optional_key(store, &config, "ProxyType", raw.proxy_type.as_deref())?;
            }
            apply_kde_optional_key(store, &config, "httpProxy", raw.http_proxy.as_deref())?;
            apply_kde_optional_key(store, &config, "httpsProxy", raw.https_proxy.as_deref())?;
            apply_kde_optional_key(store, &config, "socksProxy", raw.socks_proxy.as_deref())?;
            apply_kde_optional_key(store, &config, "NoProxyFor", raw.no_proxy_for.as_deref())?;
            apply_kde_optional_key(
                store,
                &config,
                "Proxy Config Script",
                raw.proxy_config_script.as_deref(),
            )?;
            apply_kde_optional_key(
                store,
                &config,
                "ReversedException",
                raw.reversed_exception.as_deref(),
            )?;
            if !restoring_disabled {
                apply_kde_optional_key(store, &config, "ProxyType", raw.proxy_type.as_deref())?;
            }
            if !raw.file_existed
                && config.is_file()
                && kde_config_has_no_entries(&fs::read_to_string(&config).map_err(platform_error)?)
            {
                fs::remove_file(&config).map_err(platform_error)?;
            }
            return Ok(());
        }

        if let Some(parent) = config.parent() {
            fs::create_dir_all(parent).map_err(platform_error)?;
        }
        let state = &snapshot.service;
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

        if manual_on
            && config.is_file()
            && store
                .read_key(&config, "ReversedException")?
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        {
            store.write_key(&config, "ReversedException", "false")?;
        }
        store.write_key(
            &config,
            "httpProxy",
            &format_kde_proxy("http", &state.web.endpoint),
        )?;
        store.write_key(
            &config,
            "httpsProxy",
            &format_kde_proxy("http", &state.secure_web.endpoint),
        )?;
        store.write_key(
            &config,
            "socksProxy",
            &format_kde_proxy("socks", &state.socks.endpoint),
        )?;
        store.write_key(&config, "NoProxyFor", &format_bypass(&state.bypass, ','))?;
        store.write_key(
            &config,
            "Proxy Config Script",
            state.auto_proxy.url.as_deref().unwrap_or(""),
        )?;
        store.write_key(&config, "ProxyType", mode)?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux_native {
    use super::linux_backend::{
        GNOME_PROXY_SCHEMA, GnomeStore, KdeStore, read_gnome, read_kde, write_gnome, write_kde,
    };
    use super::*;
    use std::env;
    use std::path::PathBuf;
    use std::process::Command;

    const KDE_ABSENT_SENTINEL: &str = "__VERGE_KDE_KEY_ABSENT__";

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

    fn find_kde_tool(base: &str) -> Option<String> {
        let preferred = if env::var("KDE_SESSION_VERSION").as_deref() == Ok("5") {
            [format!("{base}5"), format!("{base}6")]
        } else {
            [format!("{base}6"), format!("{base}5")]
        };
        preferred.into_iter().find(|cand| command_exists(cand))
    }

    pub fn probe_gnome_backend() -> Result<(), String> {
        if !command_exists("gsettings") {
            return Err("GNOME desktop detected, but `gsettings` is not installed".into());
        }
        let writable = run_checked(
            sanitized_command("gsettings").args(["writable", GNOME_PROXY_SCHEMA, "mode"]),
            "gsettings writable mode",
        )
        .map_err(|error| {
            format!(
                "GNOME proxy schema `{GNOME_PROXY_SCHEMA}` is unavailable: {}",
                error.message
            )
        })?;
        if writable.eq_ignore_ascii_case("false") {
            return Err(format!(
                "GNOME proxy schema `{GNOME_PROXY_SCHEMA}` is locked read-only"
            ));
        }
        Ok(())
    }

    pub fn probe_kde_backend() -> Result<(), String> {
        if find_kde_tool("kreadconfig").is_none() || find_kde_tool("kwriteconfig").is_none() {
            return Err(
                "KDE desktop detected, but `kreadconfig`/`kwriteconfig` tools are not installed"
                    .into(),
            );
        }
        kde_kioslaverc_path().map(|_| ()).map_err(|e| e.message)
    }

    struct SystemGnomeStore {
        has_dconf: bool,
    }

    impl SystemGnomeStore {
        fn new() -> Self {
            Self {
                has_dconf: command_exists("dconf"),
            }
        }
    }

    impl GnomeStore for SystemGnomeStore {
        fn gsettings_get(&mut self, schema: &str, key: &str) -> Result<String, AppError> {
            run_checked(
                sanitized_command("gsettings").args(["get", schema, key]),
                &format!("gsettings get {schema} {key}"),
            )
        }

        fn gsettings_set(&mut self, schema: &str, key: &str, value: &str) -> Result<(), AppError> {
            run_checked(
                sanitized_command("gsettings").args(["set", schema, key, value]),
                &format!("gsettings set {schema} {key}"),
            )
            .map(|_| ())
        }

        fn gsettings_reset(&mut self, schema: &str, key: &str) -> Result<(), AppError> {
            run_checked(
                sanitized_command("gsettings").args(["reset", schema, key]),
                &format!("gsettings reset {schema} {key}"),
            )
            .map(|_| ())
        }

        fn dconf_is_set(&mut self, path: &str) -> Option<bool> {
            if !self.has_dconf {
                return None;
            }
            let output = sanitized_command("dconf")
                .args(["read", path])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let stdout = String::from_utf8(output.stdout).ok()?;
            Some(!stdout.trim().is_empty())
        }
    }

    struct SystemKdeStore {
        reader: Option<String>,
        writer: Option<String>,
    }

    impl SystemKdeStore {
        fn new() -> Self {
            Self {
                reader: find_kde_tool("kreadconfig"),
                writer: find_kde_tool("kwriteconfig"),
            }
        }
    }

    impl KdeStore for SystemKdeStore {
        fn config_path(&self) -> Result<PathBuf, AppError> {
            kde_kioslaverc_path()
        }

        fn ensure_tools(&self) -> Result<(), AppError> {
            if self.reader.is_none() || self.writer.is_none() {
                return Err(platform_error(
                    "KDE desktop detected, but `kreadconfig`/`kwriteconfig` tools are not installed",
                ));
            }
            Ok(())
        }

        fn read_key(&mut self, config: &Path, key: &str) -> Result<Option<String>, AppError> {
            let reader = self
                .reader
                .as_deref()
                .ok_or_else(|| platform_error("KDE `kreadconfig` tool is not installed"))?;
            let config_str = config
                .to_str()
                .ok_or_else(|| platform_error("KDE kioslaverc path is not valid UTF-8"))?;
            let value = run_checked(
                sanitized_command(reader).args([
                    "--file",
                    config_str,
                    "--group",
                    "Proxy Settings",
                    "--key",
                    key,
                    "--default",
                    KDE_ABSENT_SENTINEL,
                ]),
                &format!("{reader} {key}"),
            )?;
            if value == KDE_ABSENT_SENTINEL {
                Ok(None)
            } else {
                Ok(Some(value))
            }
        }

        fn write_key(&mut self, config: &Path, key: &str, value: &str) -> Result<(), AppError> {
            let writer = self
                .writer
                .as_deref()
                .ok_or_else(|| platform_error("KDE `kwriteconfig` tool is not installed"))?;
            let config_str = config
                .to_str()
                .ok_or_else(|| platform_error("KDE kioslaverc path is not valid UTF-8"))?;
            run_checked(
                sanitized_command(writer).args([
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
        }

        fn delete_key(&mut self, config: &Path, key: &str) -> Result<(), AppError> {
            let writer = self
                .writer
                .as_deref()
                .ok_or_else(|| platform_error("KDE `kwriteconfig` tool is not installed"))?;
            let config_str = config
                .to_str()
                .ok_or_else(|| platform_error("KDE kioslaverc path is not valid UTF-8"))?;
            run_checked(
                sanitized_command(writer).args([
                    "--file",
                    config_str,
                    "--group",
                    "Proxy Settings",
                    "--key",
                    key,
                    "--delete",
                ]),
                &format!("{writer} --delete {key}"),
            )
            .map(|_| ())
        }
    }

    fn resolve_backend(backend_hint: Option<&str>) -> Result<LinuxDesktopBackend, AppError> {
        match backend_hint {
            Some(hint) => LinuxDesktopBackend::from_hint(hint),
            None => detect_linux_desktop_from_env(&LinuxDesktopEnv::from_process())
                .map_err(platform_error),
        }
    }

    pub fn read_linux_proxy(
        service: &str,
        backend_hint: Option<&str>,
    ) -> Result<DesktopServiceSnapshot, AppError> {
        match resolve_backend(backend_hint)? {
            LinuxDesktopBackend::Gnome => {
                probe_gnome_backend().map_err(platform_error)?;
                let mut store = SystemGnomeStore::new();
                read_gnome(&mut store, service)
            }
            LinuxDesktopBackend::Kde => {
                let mut store = SystemKdeStore::new();
                read_kde(&mut store, service)
            }
        }
    }

    pub fn write_linux_proxy(snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
        let backend = match &snapshot.linux_snapshot {
            Some(LinuxProxySnapshot::Gnome(_)) => LinuxDesktopBackend::Gnome,
            Some(LinuxProxySnapshot::Kde(_)) => LinuxDesktopBackend::Kde,
            None => resolve_backend(snapshot.linux_backend.as_deref())?,
        };
        match backend {
            LinuxDesktopBackend::Gnome => {
                probe_gnome_backend().map_err(platform_error)?;
                let mut store = SystemGnomeStore::new();
                write_gnome(&mut store, snapshot)
            }
            LinuxDesktopBackend::Kde => {
                let mut store = SystemKdeStore::new();
                write_kde(&mut store, snapshot)
            }
        }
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
        block_commit: Option<PathBuf>,
    }

    impl FakeBackend {
        fn with_snapshot(snapshot: DesktopServiceSnapshot) -> Self {
            Self {
                snapshot: Some(snapshot),
                fail_writes: 0,
                ignore_writes: false,
                block_commit: None,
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
                    linux_snapshot: None,
                }
            }))
        }

        fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
            if self.fail_writes > 0 {
                self.fail_writes -= 1;
                return Err(platform_error("simulated write failure"));
            }
            if let Some(tmp) = &self.block_commit {
                if tmp.is_dir() {
                    // Unblock writing the old record on rollback.
                    fs::remove_dir(tmp).unwrap();
                    self.block_commit = None;
                } else {
                    fs::create_dir(tmp).unwrap();
                }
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
            linux_snapshot: None,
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
    fn recovery_commit_failure_rolls_back_native_state_and_previous_journal() {
        let dir = TempDir::new("recovery-commit-failure");
        let path = dir.0.join("recovery.json");
        let mut proxy = DesktopSystemProxy::new(FakeBackend::default(), &path);
        let services = proxy.list_network_services().unwrap();
        let target = SystemProxyTarget::Pac {
            url: "http://localhost/verge.pac".into(),
        };
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        proxy.backend.block_commit = Some(tmp.clone());
        assert!(proxy.configure(&services, &target).is_err());
        assert!(!proxy.state(&services).unwrap().unified_enabled());
        assert!(!path.exists());

        proxy.configure(&services, &target).unwrap();
        let saved = fs::read(&path).unwrap();
        proxy.backend.block_commit = Some(tmp);
        let next = SystemProxyTarget::Pac {
            url: "http://localhost/next.pac".into(),
        };
        assert!(proxy.configure(&services, &next).is_err());
        assert!(target.matches(&proxy.state(&services).unwrap()));
        assert_eq!(fs::read(&path).unwrap(), saved);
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
            linux_snapshot: None,
            owner_id: None,
            applied_target: None,
            applied_linux: None,
            pending_target: None,
            pending_linux: None,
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
            linux_snapshot: None,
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
            linux_snapshot: None,
        };
        let verge_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };

        // 1. Matching owner + matching live OS proxy restores original settings.
        let mut proxy =
            DesktopSystemProxy::new(FakeBackend::with_snapshot(original.clone()), &recovery_path)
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
            linux_snapshot: None,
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
        let mut daemon2 =
            DesktopSystemProxy::new(FakeBackend::with_snapshot(user_new.clone()), &recovery_path)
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

    #[test]
    fn linux_desktop_detection_and_support_never_fallback_to_gnome_on_unknown_env() {
        let gnome_ok = || Ok(());
        let kde_ok = || Ok(());

        // Supported GNOME / KDE variants
        for (current, expected) in [
            ("ubuntu:GNOME", LinuxDesktopBackend::Gnome),
            ("GNOME", LinuxDesktopBackend::Gnome),
            ("X-Cinnamon", LinuxDesktopBackend::Gnome),
            ("Budgie:GNOME", LinuxDesktopBackend::Gnome),
            ("Pantheon", LinuxDesktopBackend::Gnome),
            ("Unity", LinuxDesktopBackend::Gnome),
            ("KDE", LinuxDesktopBackend::Kde),
            ("plasma:KDE", LinuxDesktopBackend::Kde),
        ] {
            let env = LinuxDesktopEnv {
                xdg_current_desktop: Some(current.into()),
                ..Default::default()
            };
            assert_eq!(detect_linux_desktop_from_env(&env).unwrap(), expected);
            let support = evaluate_linux_proxy_support(&env, gnome_ok, kde_ok);
            assert!(support.is_supported());
            assert_eq!(support.backend, Some(expected.as_str()));
            assert!(support.reason.is_none());
        }

        // Session path / fallback env vars when XDG_CURRENT_DESKTOP is absent
        let plasma_session = LinuxDesktopEnv {
            desktop_session: Some("/usr/share/wayland-sessions/plasmawayland".into()),
            ..Default::default()
        };
        assert_eq!(
            detect_linux_desktop_from_env(&plasma_session).unwrap(),
            LinuxDesktopBackend::Kde
        );

        let kde_legacy = LinuxDesktopEnv {
            kde_full_session: Some("true".into()),
            ..Default::default()
        };
        assert_eq!(
            detect_linux_desktop_from_env(&kde_legacy).unwrap(),
            LinuxDesktopBackend::Kde
        );

        // Unknown / unsupported desktops must NEVER fall back to GNOME
        for unknown in ["sway", "Hyprland", "XFCE", "i3", "LXQt", "COSMIC"] {
            let env = LinuxDesktopEnv {
                xdg_current_desktop: Some(unknown.into()),
                // Even stale KDE/GNOME fallback vars must not override explicit XDG_CURRENT_DESKTOP.
                kde_full_session: Some("true".into()),
                gnome_desktop_session_id: Some("deprecated".into()),
                ..Default::default()
            };
            let support = evaluate_linux_proxy_support(&env, gnome_ok, kde_ok);
            assert!(!support.is_supported(), "{unknown} must be unsupported");
            assert_eq!(support.backend, None);
            assert!(support.reason.as_deref().unwrap().contains(unknown));
        }

        // Completely empty / headless env must be unsupported
        let headless = LinuxDesktopEnv::default();
        let support = evaluate_linux_proxy_support(&headless, gnome_ok, kde_ok);
        assert!(!support.is_supported());
        assert_eq!(support.backend, None);

        // Supported desktop with missing CLI tools / schema must report unsupported with reason
        let gnome_env = LinuxDesktopEnv {
            xdg_current_desktop: Some("GNOME".into()),
            ..Default::default()
        };
        let missing_gsettings =
            evaluate_linux_proxy_support(&gnome_env, || Err("gsettings missing".into()), kde_ok);
        assert!(!missing_gsettings.is_supported());
        assert_eq!(
            missing_gsettings.reason.as_deref(),
            Some("gsettings missing")
        );

        let kde_env = LinuxDesktopEnv {
            xdg_current_desktop: Some("KDE".into()),
            ..Default::default()
        };
        let missing_kwrite =
            evaluate_linux_proxy_support(&kde_env, gnome_ok, || Err("kwriteconfig missing".into()));
        assert!(!missing_kwrite.is_supported());
        assert_eq!(
            missing_kwrite.reason.as_deref(),
            Some("kwriteconfig missing")
        );

        assert_eq!(
            LinuxDesktopBackend::from_hint("gnome").unwrap(),
            LinuxDesktopBackend::Gnome
        );
        assert_eq!(
            LinuxDesktopBackend::from_hint("kde").unwrap(),
            LinuxDesktopBackend::Kde
        );
        assert!(LinuxDesktopBackend::from_hint("sway").is_err());
        assert!(LinuxDesktopBackend::from_hint("").is_err());
    }

    struct FakeGnomeStore {
        defaults: std::collections::BTreeMap<(String, String), String>,
        overrides: std::collections::BTreeMap<(String, String), String>,
        dconf_available: bool,
        resets: Vec<(String, String)>,
        sets: Vec<(String, String, String)>,
        crash_after_sets: Option<usize>,
    }

    impl FakeGnomeStore {
        fn fresh(dconf_available: bool) -> Self {
            let mut defaults = std::collections::BTreeMap::new();
            defaults.insert(
                ("org.gnome.system.proxy".into(), "mode".into()),
                "'none'".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy".into(), "ignore-hosts".into()),
                "['localhost', '127.0.0.0/8', '::1']".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy".into(), "autoconfig-url".into()),
                "''".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy.http".into(), "host".into()),
                "''".into(),
            );
            // Real GNOME schema default for HTTP proxy port is 8080, not 0.
            defaults.insert(
                ("org.gnome.system.proxy.http".into(), "port".into()),
                "8080".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy.https".into(), "host".into()),
                "''".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy.https".into(), "port".into()),
                "0".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy.socks".into(), "host".into()),
                "''".into(),
            );
            defaults.insert(
                ("org.gnome.system.proxy.socks".into(), "port".into()),
                "0".into(),
            );
            Self {
                defaults,
                overrides: std::collections::BTreeMap::new(),
                dconf_available,
                resets: Vec::new(),
                sets: Vec::new(),
                crash_after_sets: None,
            }
        }

        fn dconf_path_to_key(path: &str) -> (String, String) {
            let rest = path.strip_prefix("/system/proxy/").unwrap();
            if let Some((proto, key)) = rest.split_once('/') {
                (format!("org.gnome.system.proxy.{proto}"), key.to_owned())
            } else {
                ("org.gnome.system.proxy".into(), rest.to_owned())
            }
        }
    }

    impl linux_backend::GnomeStore for FakeGnomeStore {
        fn gsettings_get(&mut self, schema: &str, key: &str) -> Result<String, AppError> {
            let k = (schema.to_owned(), key.to_owned());
            if let Some(val) = self.overrides.get(&k) {
                return Ok(val.clone());
            }
            self.defaults
                .get(&k)
                .cloned()
                .ok_or_else(|| platform_error(format!("unknown key {schema} {key}")))
        }

        fn gsettings_set(&mut self, schema: &str, key: &str, value: &str) -> Result<(), AppError> {
            let stored = if key == "ignore-hosts" && value.trim() == "[]" {
                "@as []".to_owned()
            } else {
                value.to_owned()
            };
            self.sets
                .push((schema.to_owned(), key.to_owned(), stored.clone()));
            self.overrides
                .insert((schema.to_owned(), key.to_owned()), stored);
            if self.crash_after_sets == Some(self.sets.len()) {
                self.crash_after_sets = None;
                panic!("simulated daemon crash during a native write");
            }
            Ok(())
        }

        fn gsettings_reset(&mut self, schema: &str, key: &str) -> Result<(), AppError> {
            self.resets.push((schema.to_owned(), key.to_owned()));
            self.overrides.remove(&(schema.to_owned(), key.to_owned()));
            Ok(())
        }

        fn dconf_is_set(&mut self, path: &str) -> Option<bool> {
            if !self.dconf_available {
                return None;
            }
            let k = Self::dconf_path_to_key(path);
            Some(self.overrides.contains_key(&k))
        }
    }

    struct GnomeTestBackend(FakeGnomeStore);

    impl DesktopProxyBackend for GnomeTestBackend {
        fn read_service(
            &mut self,
            service: &str,
            _linux_backend_hint: Option<&str>,
        ) -> Result<DesktopServiceSnapshot, AppError> {
            linux_backend::read_gnome(&mut self.0, service)
        }

        fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
            linux_backend::write_gnome(&mut self.0, snapshot)
        }
    }

    #[test]
    fn bypass_only_edit_does_not_leave_a_dead_linux_endpoint_enabled() {
        let dir = TempDir::new("linux-bypass-edit");
        let mut proxy = DesktopSystemProxy::new(
            GnomeTestBackend(FakeGnomeStore::fresh(true)),
            dir.0.join("recovery.json"),
        );
        let services = proxy.list_network_services().unwrap();
        proxy
            .configure(
                &services,
                &SystemProxyTarget::Manual {
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                    bypass: vec!["localhost".into()],
                },
            )
            .unwrap();
        proxy.backend.0.overrides.insert(
            (
                linux_backend::GNOME_PROXY_SCHEMA.into(),
                "ignore-hosts".into(),
            ),
            "['example.test']".into(),
        );
        let restored = proxy.recover_stale_on_startup().unwrap();
        let service = &restored.services[0];
        assert!(!service.web.enabled && !service.secure_web.enabled && !service.socks.enabled);
        assert_eq!(service.bypass, ["example.test"]);
    }

    #[test]
    fn linux_recovery_merges_user_edits_across_mode_changes_and_rewrites() {
        let dir = TempDir::new("linux-edits");
        let mut proxy = DesktopSystemProxy::new(
            GnomeTestBackend(FakeGnomeStore::fresh(true)),
            dir.0.join("recovery.json"),
        );
        let services = proxy.list_network_services().unwrap();
        let pac = SystemProxyTarget::Pac {
            url: "http://localhost/verge.pac".into(),
        };
        let manual = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        let key = |name: &str| {
            (
                linux_backend::GNOME_PROXY_SCHEMA.to_owned(),
                name.to_owned(),
            )
        };
        proxy.configure(&services, &pac).unwrap();
        proxy
            .backend
            .0
            .overrides
            .insert(key("ignore-hosts"), "['example.test']".into());
        proxy.backend.0.overrides.insert(
            ("org.gnome.system.proxy.http".into(), "port".into()),
            "3128".into(),
        );
        proxy.configure(&services, &manual).unwrap();
        proxy.backend.0.overrides.insert(
            key("autoconfig-url"),
            "'http://example.test/user.pac'".into(),
        );
        proxy
            .remap_endpoints(
                &services,
                &ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                None,
                &ProxyEndpoint::new("127.0.0.1", 7898).unwrap(),
            )
            .unwrap();
        let restored = proxy.recover_stale_on_startup().unwrap();
        let service = &restored.services[0];
        assert!(!service.web.enabled && !service.auto_proxy.enabled);
        assert_eq!(service.web.endpoint.port, 3128);
        assert_eq!(service.bypass, ["example.test"]);
        assert_eq!(
            service.auto_proxy.url.as_deref(),
            Some("http://example.test/user.pac")
        );
        assert_eq!(proxy.backend.0.overrides.len(), 3);
    }

    #[test]
    fn linux_settings_rollback_restores_inactive_values_when_switching_modes() {
        let dir = TempDir::new("linux-rollback");
        let mut proxy = DesktopSystemProxy::new(
            GnomeTestBackend(FakeGnomeStore::fresh(true)),
            dir.0.join("recovery.json"),
        );
        let services = proxy.list_network_services().unwrap();
        let pac = SystemProxyTarget::Pac {
            url: "http://localhost/verge.pac".into(),
        };
        let manual = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        for (first, next) in [(&manual, &pac), (&pac, &manual)] {
            let previous = proxy.configure(&services, first).unwrap();
            proxy.configure(&services, next).unwrap();
            proxy.restore_snapshot(&previous).unwrap();
            assert_eq!(proxy.state(&services).unwrap(), previous);
            proxy.disable(&services).unwrap();
            assert!(proxy.backend.0.overrides.is_empty());
        }
    }

    #[test]
    fn interrupted_first_enable_and_port_rewrite_restore_partial_native_writes() {
        for rewrite in [false, true] {
            let dir = TempDir::new("linux-interrupted");
            let path = dir.0.join("recovery.json");
            let mut proxy =
                DesktopSystemProxy::new(GnomeTestBackend(FakeGnomeStore::fresh(true)), &path);
            let services = proxy.list_network_services().unwrap();
            let manual = |port| SystemProxyTarget::Manual {
                endpoint: ProxyEndpoint::new("127.0.0.1", port).unwrap(),
                bypass: vec!["localhost".into()],
            };
            if rewrite {
                proxy.configure(&services, &manual(7897)).unwrap();
            }
            proxy.backend.0.crash_after_sets = Some(proxy.backend.0.sets.len() + 2);
            let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                proxy.configure(&services, &manual(7898))
            }));
            assert!(crash.is_err());
            let record = read_desktop_recovery(&path).unwrap();
            assert_eq!(record.pending_target, Some(manual(7898)));
            let live = proxy.state(&services).unwrap();
            assert_eq!(live.services[0].web.endpoint.port, 7898);
            assert_ne!(live.services[0].secure_web.endpoint.port, 7898);
            assert!(matches!(
                proxy.recover_pending_if_owned(None, None).unwrap(),
                OwnedRecoveryOutcome::Restored(_)
            ));
            assert!(proxy.backend.0.overrides.is_empty());
            assert!(!path.exists());
        }
    }

    #[test]
    fn linux_user_takeover_blocks_resume_until_successful_explicit_enable() {
        let dir = TempDir::new("linux-takeover");
        let path = dir.0.join("recovery.json");
        let block = proxy_resume_block_path(&path);
        let mut proxy =
            DesktopSystemProxy::new(GnomeTestBackend(FakeGnomeStore::fresh(true)), &path);
        let services = proxy.list_network_services().unwrap();
        let old = SystemProxyTarget::Pac {
            url: "http://localhost/old.pac".into(),
        };
        let new = SystemProxyTarget::Pac {
            url: "http://localhost/new.pac".into(),
        };
        proxy.configure(&services, &old).unwrap();
        proxy.configure(&services, &new).unwrap();
        proxy.backend.0.overrides.insert(
            (
                linux_backend::GNOME_PROXY_SCHEMA.into(),
                "autoconfig-url".into(),
            ),
            "'http://localhost/old.pac'".into(),
        );
        // Even a stale watcher still armed for the old URL cannot claim it.
        assert!(matches!(
            proxy.recover_pending_if_owned(None, Some(&old)).unwrap(),
            OwnedRecoveryOutcome::SkippedUserModified(_)
        ));
        assert!(old.matches(&proxy.state(&services).unwrap()));
        assert!(block.is_file() && !path.exists());
        fs::write(&path, "malformed").unwrap();
        assert!(proxy.configure(&services, &new).is_err());
        assert!(old.matches(&proxy.state(&services).unwrap()));
        assert!(block.is_file());
        fs::remove_file(&path).unwrap();
        proxy.configure(&services, &new).unwrap();
        assert!(!block.exists());
        assert!(old.matches(&proxy.disable(&services).unwrap()));
    }

    #[test]
    fn gnome_restores_empty_host_default_port_8080_and_distinguishes_explicit_overrides() {
        let dir = TempDir::new("gnome-default-vs-explicit");
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };

        // 1. Fresh GNOME (no dconf overrides, http.host='' and http.port=8080 default):
        // after enable -> disable, every key must be reset (no stray dconf overrides)
        // and http.port must stay 8080, never clobbered to 0.
        let mut proxy = DesktopSystemProxy::new(
            GnomeTestBackend(FakeGnomeStore::fresh(true)),
            dir.0.join("fresh.json"),
        );
        let services = proxy.list_network_services().unwrap();
        let before = proxy.state(&services).unwrap();
        assert!(!before.services[0].web.enabled);
        assert_eq!(before.services[0].web.endpoint.host, "");
        assert_eq!(before.services[0].web.endpoint.port, 8080);

        proxy.configure(&services, &target).unwrap();
        assert!(!proxy.backend.0.overrides.is_empty());
        proxy.disable(&services).unwrap();
        assert!(
            proxy.backend.0.overrides.is_empty(),
            "all originally unset GNOME keys must be reset back to schema defaults"
        );
        assert!(
            proxy
                .backend
                .0
                .resets
                .contains(&("org.gnome.system.proxy.http".into(), "port".into()))
        );
        let after = proxy.state(&services).unwrap();
        assert_eq!(after.services[0].web.endpoint.port, 8080);

        // 2. Mixed explicit overrides: user explicitly set http.host='', http.port=8080,
        // ignore-hosts=@as [], mode='none', while leaving https/socks unset.
        let mut mixed_store = FakeGnomeStore::fresh(true);
        mixed_store.overrides.insert(
            ("org.gnome.system.proxy.http".into(), "host".into()),
            "''".into(),
        );
        mixed_store.overrides.insert(
            ("org.gnome.system.proxy.http".into(), "port".into()),
            "8080".into(),
        );
        mixed_store.overrides.insert(
            ("org.gnome.system.proxy".into(), "ignore-hosts".into()),
            "@as []".into(),
        );
        mixed_store.overrides.insert(
            ("org.gnome.system.proxy".into(), "mode".into()),
            "'none'".into(),
        );
        let mut mixed_proxy =
            DesktopSystemProxy::new(GnomeTestBackend(mixed_store), dir.0.join("mixed.json"));
        mixed_proxy.configure(&services, &target).unwrap();
        mixed_proxy.backend.0.resets.clear();
        mixed_proxy.backend.0.sets.clear();
        mixed_proxy.disable(&services).unwrap();

        // Explicit keys stayed explicitly overridden with exact values.
        assert_eq!(
            mixed_proxy
                .backend
                .0
                .overrides
                .get(&("org.gnome.system.proxy.http".into(), "port".into()))
                .map(String::as_str),
            Some("8080")
        );
        assert_eq!(
            mixed_proxy
                .backend
                .0
                .overrides
                .get(&("org.gnome.system.proxy".into(), "ignore-hosts".into()))
                .map(String::as_str),
            Some("@as []")
        );
        assert_eq!(
            mixed_proxy
                .backend
                .0
                .overrides
                .get(&("org.gnome.system.proxy".into(), "mode".into()))
                .map(String::as_str),
            Some("'none'")
        );
        // Originally unset keys were reset, not left overridden.
        assert!(
            !mixed_proxy
                .backend
                .0
                .overrides
                .contains_key(&("org.gnome.system.proxy.https".into(), "port".into()))
        );
        assert!(
            !mixed_proxy
                .backend
                .0
                .overrides
                .contains_key(&("org.gnome.system.proxy.socks".into(), "port".into()))
        );

        // 3. Fallback when dconf CLI is unavailable: http.port=8080 is still preserved!
        let mut no_dconf_proxy = DesktopSystemProxy::new(
            GnomeTestBackend(FakeGnomeStore::fresh(false)),
            dir.0.join("no-dconf.json"),
        );
        no_dconf_proxy.configure(&services, &target).unwrap();
        no_dconf_proxy.disable(&services).unwrap();
        let after_no_dconf = no_dconf_proxy.state(&services).unwrap();
        assert_eq!(after_no_dconf.services[0].web.endpoint.host, "");
        assert_eq!(after_no_dconf.services[0].web.endpoint.port, 8080);
        assert!(!after_no_dconf.services[0].web.enabled);
    }

    /// File-backed KDE kioslaverc simulator mirroring kreadconfig/kwriteconfig
    /// including absent keys, explicit empty values, `--delete`, and unrelated sections.
    struct FakeKdeStore {
        path: PathBuf,
    }

    impl FakeKdeStore {
        fn parse_sections(content: &str) -> Vec<(String, Vec<(String, String)>)> {
            let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if trimmed.starts_with('[') && trimmed.ends_with(']') {
                    sections.push((trimmed.to_owned(), Vec::new()));
                } else if let Some((k, v)) = line.split_once('=') {
                    if sections.is_empty() {
                        sections.push((String::new(), Vec::new()));
                    }
                    sections
                        .last_mut()
                        .unwrap()
                        .1
                        .push((k.trim().to_owned(), v.to_owned()));
                }
            }
            sections
        }

        fn write_sections(path: &Path, sections: &[(String, Vec<(String, String)>)]) {
            let mut out = String::new();
            for (header, entries) in sections {
                if entries.is_empty() {
                    continue;
                }
                if !header.is_empty() {
                    out.push_str(header);
                    out.push('\n');
                }
                for (k, v) in entries {
                    out.push_str(k);
                    out.push('=');
                    out.push_str(v);
                    out.push('\n');
                }
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, out).unwrap();
        }
    }

    impl linux_backend::KdeStore for FakeKdeStore {
        fn config_path(&self) -> Result<PathBuf, AppError> {
            Ok(self.path.clone())
        }

        fn ensure_tools(&self) -> Result<(), AppError> {
            Ok(())
        }

        fn read_key(&mut self, config: &Path, key: &str) -> Result<Option<String>, AppError> {
            if !config.is_file() {
                return Ok(None);
            }
            let content = fs::read_to_string(config).unwrap();
            for (header, entries) in Self::parse_sections(&content) {
                if header == "[Proxy Settings]" {
                    for (k, v) in entries {
                        if k == key {
                            return Ok(Some(v));
                        }
                    }
                }
            }
            Ok(None)
        }

        fn write_key(&mut self, config: &Path, key: &str, value: &str) -> Result<(), AppError> {
            let content = fs::read_to_string(config).unwrap_or_default();
            let mut sections = Self::parse_sections(&content);
            if let Some((_, entries)) = sections.iter_mut().find(|(h, _)| h == "[Proxy Settings]") {
                if let Some(pair) = entries.iter_mut().find(|(k, _)| k == key) {
                    pair.1 = value.to_owned();
                } else {
                    entries.push((key.to_owned(), value.to_owned()));
                }
            } else {
                sections.push((
                    "[Proxy Settings]".into(),
                    vec![(key.to_owned(), value.to_owned())],
                ));
            }
            Self::write_sections(config, &sections);
            Ok(())
        }

        fn delete_key(&mut self, config: &Path, key: &str) -> Result<(), AppError> {
            if !config.is_file() {
                return Ok(());
            }
            let content = fs::read_to_string(config).unwrap_or_default();
            let mut sections = Self::parse_sections(&content);
            if let Some((_, entries)) = sections.iter_mut().find(|(h, _)| h == "[Proxy Settings]") {
                entries.retain(|(k, _)| k != key);
            }
            Self::write_sections(config, &sections);
            Ok(())
        }
    }

    struct KdeTestBackend(FakeKdeStore);

    impl DesktopProxyBackend for KdeTestBackend {
        fn read_service(
            &mut self,
            service: &str,
            _linux_backend_hint: Option<&str>,
        ) -> Result<DesktopServiceSnapshot, AppError> {
            linux_backend::read_kde(&mut self.0, service)
        }

        fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
            linux_backend::write_kde(&mut self.0, snapshot)
        }
    }

    #[test]
    fn kde_keeps_user_reversed_exception_and_inactive_keys_on_disable() {
        use linux_backend::KdeStore;
        let dir = TempDir::new("kde-edits");
        let path = dir.0.join("kioslaverc");
        let mut proxy = DesktopSystemProxy::new(
            KdeTestBackend(FakeKdeStore { path: path.clone() }),
            dir.0.join("recovery.json"),
        );
        let services = proxy.list_network_services().unwrap();
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec![],
        };
        proxy.configure(&services, &target).unwrap();
        proxy
            .backend
            .0
            .write_key(&path, "ReversedException", "true")
            .unwrap();
        proxy
            .backend
            .0
            .write_key(&path, "Proxy Config Script", "http://example.test/user.pac")
            .unwrap();
        proxy.disable(&services).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("ReversedException=true"));
        assert!(content.contains("Proxy Config Script=http://example.test/user.pac"));
        assert!(!content.contains("ProxyType=") && !content.contains("httpProxy="));
    }

    #[test]
    fn kde_preserves_missing_defaults_and_original_custom_kioslaverc() {
        let dir = TempDir::new("kde-lossless");
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into(), "127.0.0.1".into()],
        };

        // 1. Fresh KDE without kioslaverc: created during enable, removed cleanly on disable.
        let fresh_rc = dir.0.join("fresh-kioslaverc");
        let mut fresh_proxy = DesktopSystemProxy::new(
            KdeTestBackend(FakeKdeStore {
                path: fresh_rc.clone(),
            }),
            dir.0.join("fresh-recovery.json"),
        );
        let services = fresh_proxy.list_network_services().unwrap();
        assert!(!fresh_rc.exists());
        fresh_proxy.configure(&services, &target).unwrap();
        assert!(fresh_rc.is_file());
        fresh_proxy.disable(&services).unwrap();
        assert!(
            !fresh_rc.exists(),
            "empty kioslaverc created by Verge must be removed on restore"
        );

        // 2. Fresh KDE where another KDE app adds [General] while Verge is active:
        // Verge deletes its proxy keys and keeps [General] intact without deleting the file.
        let shared_rc = dir.0.join("shared-kioslaverc");
        let mut shared_proxy = DesktopSystemProxy::new(
            KdeTestBackend(FakeKdeStore {
                path: shared_rc.clone(),
            }),
            dir.0.join("shared-recovery.json"),
        );
        shared_proxy.configure(&services, &target).unwrap();
        let mut content = fs::read_to_string(&shared_rc).unwrap();
        content.push_str("[General]\nKeepSetting=true\n");
        fs::write(&shared_rc, content).unwrap();
        shared_proxy.disable(&services).unwrap();
        assert!(shared_rc.is_file());
        let after_shared = fs::read_to_string(&shared_rc).unwrap();
        assert!(after_shared.contains("[General]"));
        assert!(after_shared.contains("KeepSetting=true"));
        assert!(!after_shared.contains("httpProxy="));
        assert!(!after_shared.contains("ProxyType="));

        // 3. Existing kioslaverc with custom https:// scheme, colon syntax, ReversedException,
        // explicit empty key, unrelated section, and missing socksProxy.
        let custom_rc = dir.0.join("custom-kioslaverc");
        fs::write(
            &custom_rc,
            "[General]\nPersistence=1\n\n[Proxy Settings]\nProxyType=1\nhttpProxy=http://corp.local:8080\nhttpsProxy=https://corp.local 8443\nNoProxyFor=corp.local\nProxy Config Script=\nReversedException=true\nftpProxy=ftp://corp.local 2121\n",
        )
        .unwrap();
        let mut custom_proxy = DesktopSystemProxy::new(
            KdeTestBackend(FakeKdeStore {
                path: custom_rc.clone(),
            }),
            dir.0.join("custom-recovery.json"),
        );
        custom_proxy.configure(&services, &target).unwrap();
        let active_content = fs::read_to_string(&custom_rc).unwrap();
        assert!(
            active_content.contains("ReversedException=false"),
            "Verge must disable ReversedException while owning manual proxy"
        );
        custom_proxy.disable(&services).unwrap();

        let restored = fs::read_to_string(&custom_rc).unwrap();
        assert!(restored.contains("Persistence=1"));
        assert!(restored.contains("ftpProxy=ftp://corp.local 2121"));
        assert!(restored.contains("httpProxy=http://corp.local:8080"));
        assert!(restored.contains("httpsProxy=https://corp.local 8443"));
        assert!(restored.contains("Proxy Config Script="));
        assert!(restored.contains("ReversedException=true"));
        assert!(
            !restored.contains("socksProxy="),
            "originally absent socksProxy must stay deleted after restore"
        );
    }

    #[test]
    fn recovery_lock_serializes_concurrent_recovery_and_unknown_desktop_refuses_writes() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
        use std::time::{Duration, Instant};

        // 1. Unknown desktop refuses configure without writing recovery.json.
        struct UnsupportedBackend {
            writes: usize,
        }
        impl DesktopProxyBackend for UnsupportedBackend {
            fn read_service(
                &mut self,
                _service: &str,
                _linux_backend_hint: Option<&str>,
            ) -> Result<DesktopServiceSnapshot, AppError> {
                Err(platform_error(
                    "Linux system proxy is only supported on GNOME and KDE desktops",
                ))
            }
            fn write_service(
                &mut self,
                _snapshot: &DesktopServiceSnapshot,
            ) -> Result<(), AppError> {
                self.writes += 1;
                Ok(())
            }
        }
        let dir = TempDir::new("lock-and-unsupported");
        let unsupported_recovery = dir.0.join("unsupported.json");
        let mut unsupported =
            DesktopSystemProxy::new(UnsupportedBackend { writes: 0 }, &unsupported_recovery);
        let services = unsupported.list_network_services().unwrap();
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        assert!(unsupported.configure(&services, &target).is_err());
        assert_eq!(unsupported.backend.writes, 0);
        assert!(!unsupported_recovery.exists());

        // 2. Single-writer lock serializes daemon and watcher recovery across threads.
        let recovery_path = dir.0.join("runtime").join("system-proxy-recovery.json");
        let original = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: false,
                    endpoint: ProxyEndpoint {
                        host: String::new(),
                        port: 8080,
                    },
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
                bypass: vec!["localhost".into()],
            },
            auto_detect: None,
            linux_backend: Some("gnome".into()),
            linux_snapshot: None,
        };
        let mut proxy =
            DesktopSystemProxy::new(FakeBackend::with_snapshot(original.clone()), &recovery_path)
                .with_owner_id("daemon-lock-1");
        proxy.configure(&services, &target).unwrap();

        let hold = RecoveryFileLock::acquire(&recovery_path).unwrap();
        let entered = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let entered_bg = Arc::clone(&entered);
        let finished_bg = Arc::clone(&finished);
        let path_bg = recovery_path.clone();
        let target_bg = target.clone();
        let active_snap = proxy.backend.snapshot.clone().unwrap();
        let handle = std::thread::spawn(move || {
            let mut watcher_proxy =
                DesktopSystemProxy::new(FakeBackend::with_snapshot(active_snap), &path_bg)
                    .with_owner_id("daemon-lock-1");
            entered_bg.store(true, AtomicOrdering::Release);
            let outcome = watcher_proxy
                .recover_pending_if_owned(Some("daemon-lock-1"), Some(&target_bg))
                .unwrap();
            finished_bg.store(true, AtomicOrdering::Release);
            outcome
        });
        while !entered.load(AtomicOrdering::Acquire) {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(40));
        assert!(
            !finished.load(AtomicOrdering::Acquire),
            "second writer must block while recovery lock is held"
        );
        drop(hold);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !finished.load(AtomicOrdering::Acquire) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(
            handle.join().unwrap(),
            OwnedRecoveryOutcome::Restored(_)
        ));
        assert!(!recovery_path.exists());

        // 3. Legacy Linux recovery JSON without `linux_snapshot` remains backward-compatible.
        let legacy_path = dir.0.join("runtime").join("legacy-recovery.json");
        let legacy_json = r#"{
  "services": [
    {
      "service": "Default",
      "web": { "enabled": false, "endpoint": { "host": "", "port": 8080 } },
      "secure_web": { "enabled": false, "endpoint": { "host": "", "port": 0 } },
      "socks": { "enabled": false, "endpoint": { "host": "", "port": 0 } },
      "auto_proxy": { "enabled": false, "url": null },
      "bypass": ["localhost"]
    }
  ],
  "recovery_pending": true,
  "linux_backend": "gnome",
  "owner_id": "legacy-daemon",
  "applied_target": {
    "Manual": {
      "endpoint": { "host": "127.0.0.1", "port": 7897 },
      "bypass": ["localhost"]
    }
  }
}"#;
        fs::write(&legacy_path, legacy_json).unwrap();
        let active_gnome = DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                },
                secure_web: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                },
                socks: ProxyProtocolState {
                    enabled: true,
                    endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
                },
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec!["localhost".into()],
            },
            auto_detect: None,
            linux_backend: Some("gnome".into()),
            linux_snapshot: None,
        };
        let mut legacy_proxy =
            DesktopSystemProxy::new(FakeBackend::with_snapshot(active_gnome), &legacy_path);
        let restored = legacy_proxy.recover_stale_on_startup().unwrap();
        assert!(!legacy_path.exists());
        assert!(!restored.services[0].web.enabled);
        assert_eq!(restored.services[0].web.endpoint.port, 8080);
    }
}
