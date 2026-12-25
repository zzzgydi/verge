//! Headless tray types and no-op service for platforms without a native tray implementation.

use std::sync::Arc;

use crate::domain::{AppError, ErrorCode, ProfileId, ProxyGroup, RunMode};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TrayIndicator {
    #[default]
    None,
    SystemProxy,
    Tun,
}

impl TrayIndicator {
    pub fn from_state(system_proxy: bool, tun: bool) -> Self {
        if tun {
            Self::Tun
        } else if system_proxy {
            Self::SystemProxy
        } else {
            Self::None
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TrayCommand {
    ShowMainWindow,
    SetSystemProxy { enabled: bool, request_id: u64 },
    CopyProxyEnv,
    SetMode(RunMode),
    SelectProfile(ProfileId),
    SelectProxy { group: String, proxy: String },
    UpdateCurrentProfile,
    StartMitm,
    StopMitm,
    SetMitmPaused { paused: bool },
    OpenMitmPage,
    OpenDirectory(TrayDirectory),
    RestartCore,
    RestartApplication,
    Quit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrayDirectory {
    Data,
    Profiles,
    Logs,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TrayMenuState {
    pub language: String,
    pub system_proxy_enabled: bool,
    pub can_enable_system_proxy: bool,
    pub proxy_env_command: Option<String>,
    pub mode: Option<RunMode>,
    pub profiles: Vec<(ProfileId, String)>,
    pub selected_profile: Option<ProfileId>,
    pub can_update_profile: bool,
    pub can_restart_application: bool,
    pub groups: Vec<ProxyGroup>,
    pub mitm_running: bool,
    pub mitm_paused: bool,
    pub can_start_mitm: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TraySnapshot {
    pub menu: Arc<TrayMenuState>,
    pub indicator: TrayIndicator,
    pub upload_bytes_per_second: u64,
    pub download_bytes_per_second: u64,
    pub completed_system_proxy_request: u64,
}

#[derive(Default)]
pub struct TrayService;

impl TrayService {
    pub fn new() -> Result<Self, AppError> {
        Ok(Self)
    }

    pub fn bind(self, _on_command: impl Fn(TrayCommand) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(self)
    }

    pub fn write_clipboard_text(_text: &str) -> Result<(), AppError> {
        Err(AppError::new(
            ErrorCode::PlatformFailed,
            "system tray clipboard is only supported on macOS",
        ))
    }
}

#[derive(Clone)]
pub struct TrayUpdateSender {
    _tray: Arc<TrayService>,
}

impl TrayUpdateSender {
    pub fn new(tray: Arc<TrayService>) -> Self {
        Self { _tray: tray }
    }

    pub fn send(&self, _snapshot: TraySnapshot) {}

    pub fn begin_shutdown(&self) {}
}
