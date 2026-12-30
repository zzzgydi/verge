use serde::{Deserialize, Serialize};

/// Classified desktop environment for Linux system-proxy capability checks.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopEnvironmentKind {
    /// Native non-Linux desktop (macOS / Windows).
    #[default]
    Native,
    /// Linux GNOME desktop (supports gsettings system proxy).
    Gnome,
    /// Linux KDE Plasma desktop (supports kioslaverc/kwriteconfig system proxy).
    Kde,
    /// Unknown or unsupported Linux desktop (e.g. Sway, Hyprland, i3, XFCE, unset).
    Unknown,
}

/// Platform desktop capabilities reported by the daemon for UI adaptation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopCapabilities {
    /// Whether automatic system proxy configuration is supported in this desktop session.
    pub system_proxy_supported: bool,
    /// Classified desktop environment kind.
    pub desktop_kind: DesktopEnvironmentKind,
    /// Sanitized display name of the detected desktop environment, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_desktop: Option<String>,
    /// Whether global shortcuts are backed by the XDG GlobalShortcuts portal (Wayland).
    #[serde(default)]
    pub global_hotkey_uses_portal: bool,
}

impl Default for DesktopCapabilities {
    fn default() -> Self {
        Self {
            system_proxy_supported: true,
            desktop_kind: DesktopEnvironmentKind::Native,
            detected_desktop: None,
            global_hotkey_uses_portal: false,
        }
    }
}

/// Which OS/session backend drives global hotkeys.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalHotkeyBackendKind {
    #[default]
    Native,
    X11,
    WaylandPortal,
}

/// Live registration/authorization state for the configured global hotkey.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalHotkeyState {
    /// No global hotkey configured.
    #[default]
    Disabled,
    /// Waiting for the user to confirm authorization in the desktop portal prompt.
    PendingAuthorization,
    /// Global hotkey is bound and active.
    Active,
    /// User cancelled or denied the system authorization prompt, or left the shortcut unbound.
    PermissionDenied,
    /// Current session or desktop does not support global hotkeys (e.g. portal unavailable).
    Unsupported,
    /// Registration failed due to an occupied/invalid key or platform error.
    Failed,
}

/// Runtime global hotkey status pushed from the daemon to connected GUI clients.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalHotkeyStatus {
    pub backend: GlobalHotkeyBackendKind,
    pub state: GlobalHotkeyState,
    /// Trigger currently bound by the platform/portal (e.g. portal `trigger_description`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_trigger: Option<String>,
    /// Optional concise diagnostic detail when registration failed or is unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
