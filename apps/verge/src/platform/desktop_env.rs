//! Linux desktop environment and Wayland session detection.
//!
//! Used by the daemon to report desktop capabilities to the UI (such as whether
//! automatic system proxy integration is available on GNOME/KDE vs. degraded on
//! unknown desktops, and whether global hotkeys should use the XDG GlobalShortcuts
//! portal on Wayland).

#[cfg(any(target_os = "linux", test))]
use std::env;

use crate::domain::{DesktopCapabilities, DesktopEnvironmentKind};

const MAX_DESKTOP_LABEL_CHARS: usize = 48;

/// Determines whether the current Linux session is Wayland from environment values.
///
/// Prefers explicit `XDG_SESSION_TYPE` (`wayland` / `x11`) and falls back to a
/// non-empty `WAYLAND_DISPLAY`.
pub fn is_wayland_session_from_env(
    xdg_session_type: Option<&str>,
    wayland_display: Option<&str>,
) -> bool {
    if let Some(session_type) = xdg_session_type.map(str::trim).filter(|s| !s.is_empty()) {
        if session_type.eq_ignore_ascii_case("wayland") {
            return true;
        }
        if session_type.eq_ignore_ascii_case("x11") {
            return false;
        }
    }
    wayland_display.is_some_and(|value| !value.trim().is_empty())
}

/// Checks whether the current process is running in a Wayland session.
#[cfg(any(target_os = "linux", test))]
pub fn is_wayland_session() -> bool {
    is_wayland_session_from_env(
        env::var("XDG_SESSION_TYPE").ok().as_deref(),
        env::var("WAYLAND_DISPLAY").ok().as_deref(),
    )
}

fn sanitize_desktop_label(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_DESKTOP_LABEL_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn session_basename(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.rsplit('/').next().unwrap_or(trimmed).trim()
}

fn classify_session_token(token: &str) -> Option<DesktopEnvironmentKind> {
    let lower = token.to_ascii_lowercase();
    if lower == "kde" || lower.starts_with("kde-") || lower.starts_with("plasma") {
        return Some(DesktopEnvironmentKind::Kde);
    }
    if lower == "gnome"
        || lower.starts_with("gnome-")
        || lower == "ubuntu"
        || lower == "ubuntu-wayland"
        || lower == "ubuntu-xorg"
    {
        return Some(DesktopEnvironmentKind::Gnome);
    }
    None
}

/// Classifies the Linux desktop environment into GNOME, KDE, or Unknown.
///
/// Only GNOME and KDE have built-in automatic system proxy integration; all other
/// desktop environments and tiling compositors (Sway, Hyprland, i3, XFCE, COSMIC,
/// MATE, Cinnamon, LXQt, etc.) are reported as `Unknown` so the UI degrades cleanly.
pub fn detect_linux_desktop_from_env(
    xdg_current_desktop: Option<&str>,
    xdg_session_desktop: Option<&str>,
    desktop_session: Option<&str>,
) -> (DesktopEnvironmentKind, Option<String>) {
    if let Some(current) = xdg_current_desktop.map(str::trim).filter(|s| !s.is_empty()) {
        let mut is_kde = false;
        let mut is_gnome = false;
        for segment in current.split(':').map(str::trim).filter(|s| !s.is_empty()) {
            if segment.eq_ignore_ascii_case("kde") {
                is_kde = true;
            } else if segment.eq_ignore_ascii_case("gnome")
                || segment.eq_ignore_ascii_case("gnome-classic")
                || segment.eq_ignore_ascii_case("gnome-flashback")
            {
                is_gnome = true;
            }
        }
        if is_kde {
            return (DesktopEnvironmentKind::Kde, Some("KDE".into()));
        }
        if is_gnome {
            return (DesktopEnvironmentKind::Gnome, Some("GNOME".into()));
        }
        return (
            DesktopEnvironmentKind::Unknown,
            sanitize_desktop_label(current),
        );
    }

    for fallback in [xdg_session_desktop, desktop_session].into_iter().flatten() {
        let base = session_basename(fallback);
        if base.is_empty() {
            continue;
        }
        match classify_session_token(base) {
            Some(DesktopEnvironmentKind::Kde) => {
                return (DesktopEnvironmentKind::Kde, Some("KDE".into()));
            }
            Some(DesktopEnvironmentKind::Gnome) => {
                return (DesktopEnvironmentKind::Gnome, Some("GNOME".into()));
            }
            _ => {
                return (
                    DesktopEnvironmentKind::Unknown,
                    sanitize_desktop_label(base),
                );
            }
        }
    }

    (DesktopEnvironmentKind::Unknown, None)
}

/// Builds `DesktopCapabilities` for a Linux session from explicit environment values.
pub fn detect_linux_capabilities_from_env(
    xdg_current_desktop: Option<&str>,
    xdg_session_desktop: Option<&str>,
    desktop_session: Option<&str>,
    xdg_session_type: Option<&str>,
    wayland_display: Option<&str>,
) -> DesktopCapabilities {
    let (desktop_kind, detected_desktop) =
        detect_linux_desktop_from_env(xdg_current_desktop, xdg_session_desktop, desktop_session);
    let system_proxy_supported = matches!(
        desktop_kind,
        DesktopEnvironmentKind::Gnome | DesktopEnvironmentKind::Kde
    );
    let global_hotkey_uses_portal =
        is_wayland_session_from_env(xdg_session_type, wayland_display);
    DesktopCapabilities {
        system_proxy_supported,
        desktop_kind,
        detected_desktop,
        global_hotkey_uses_portal,
    }
}

/// Detects the current host's desktop capabilities.
pub fn detect_desktop_capabilities() -> DesktopCapabilities {
    #[cfg(target_os = "linux")]
    {
        let mut caps = detect_linux_capabilities_from_env(
            env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            env::var("XDG_SESSION_DESKTOP").ok().as_deref(),
            env::var("DESKTOP_SESSION").ok().as_deref(),
            env::var("XDG_SESSION_TYPE").ok().as_deref(),
            env::var("WAYLAND_DISPLAY").ok().as_deref(),
        );
        caps.system_proxy_supported = super::system_proxy_support().supported;
        caps
    }
    #[cfg(not(target_os = "linux"))]
    {
        DesktopCapabilities::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gnome_and_kde_variants() {
        for value in [
            "GNOME",
            "ubuntu:GNOME",
            "GNOME-Classic:GNOME",
            "GNOME-Flashback:GNOME",
            "pop:GNOME",
        ] {
            let (kind, label) = detect_linux_desktop_from_env(Some(value), None, None);
            assert_eq!(kind, DesktopEnvironmentKind::Gnome, "input={value}");
            assert_eq!(label.as_deref(), Some("GNOME"));
        }

        for value in ["KDE", "plasma:KDE", "KDE:plasma"] {
            let (kind, label) = detect_linux_desktop_from_env(Some(value), None, None);
            assert_eq!(kind, DesktopEnvironmentKind::Kde, "input={value}");
            assert_eq!(label.as_deref(), Some("KDE"));
        }

        let (kind, _) = detect_linux_desktop_from_env(None, Some("plasmawayland"), None);
        assert_eq!(kind, DesktopEnvironmentKind::Kde);

        let (kind, _) = detect_linux_desktop_from_env(Some(""), None, Some("/usr/share/xsessions/ubuntu-wayland"));
        assert_eq!(kind, DesktopEnvironmentKind::Gnome);
    }

    #[test]
    fn marks_unknown_and_tiling_desktops_as_unsupported_for_system_proxy() {
        for value in ["Hyprland", "sway", "i3", "XFCE", "X-Cinnamon", "MATE", "COSMIC", "niri"] {
            let caps = detect_linux_capabilities_from_env(
                Some(value),
                Some("gnome"),
                Some("ubuntu"),
                Some("wayland"),
                Some("wayland-0"),
            );
            assert_eq!(caps.desktop_kind, DesktopEnvironmentKind::Unknown, "input={value}");
            assert!(!caps.system_proxy_supported, "input={value}");
            assert_eq!(caps.detected_desktop.as_deref(), Some(value));
            assert!(caps.global_hotkey_uses_portal);
        }

        let empty = detect_linux_capabilities_from_env(None, None, None, Some("x11"), None);
        assert_eq!(empty.desktop_kind, DesktopEnvironmentKind::Unknown);
        assert!(!empty.system_proxy_supported);
        assert_eq!(empty.detected_desktop, None);
        assert!(!empty.global_hotkey_uses_portal);
    }

    #[test]
    fn wayland_session_detection_prefers_session_type_then_wayland_display() {
        assert!(is_wayland_session_from_env(Some("wayland"), None));
        assert!(is_wayland_session_from_env(Some("WAYLAND"), None));
        assert!(!is_wayland_session_from_env(Some("x11"), Some("wayland-0")));
        assert!(is_wayland_session_from_env(None, Some("wayland-0")));
        assert!(!is_wayland_session_from_env(None, Some("   ")));
        assert!(!is_wayland_session_from_env(None, None));
    }

    #[test]
    fn sanitizes_control_characters_and_long_desktop_labels() {
        let noisy = format!("  Custom\n\tWM-{}  ", "x".repeat(80));
        let (kind, label) = detect_linux_desktop_from_env(Some(&noisy), None, None);
        assert_eq!(kind, DesktopEnvironmentKind::Unknown);
        let label = label.unwrap();
        assert!(!label.chars().any(char::is_control));
        assert!(label.chars().count() <= MAX_DESKTOP_LABEL_CHARS);
    }
}
