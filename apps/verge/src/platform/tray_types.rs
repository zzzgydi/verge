use std::sync::Arc;

use crate::domain::{ProfileId, ProxyGroup, RunMode};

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
    SetSystemProxy {
        enabled: bool,
        request_id: u64,
    },
    #[cfg(target_os = "macos")]
    SetTun {
        enabled: bool,
    },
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
    #[cfg(target_os = "macos")]
    pub tun_enabled: Option<bool>,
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

#[cfg(target_os = "macos")]
impl TrayMenuState {
    pub(super) fn same_structure(&self, other: &Self) -> bool {
        self.language == other.language
            && self.tun_enabled == other.tun_enabled
            && self.mode == other.mode
            && self.profiles == other.profiles
            && self.selected_profile == other.selected_profile
            && self.can_update_profile == other.can_update_profile
            && self.can_restart_application == other.can_restart_application
            && self.groups == other.groups
            && self.mitm_running == other.mitm_running
            && self.mitm_paused == other.mitm_paused
            && self.can_start_mitm == other.can_start_mitm
    }
}
