//! XDG Desktop Portal `org.freedesktop.portal.GlobalShortcuts` (v1+) support for
//! Linux Wayland sessions (e.g. Ubuntu GNOME 50).
//!
//! Runs completely on the user session D-Bus without elevated privileges:
//! - Creates a portal session (`CreateSession`)
//! - Checks existing bindings via `ListShortcuts` on startup to avoid repeated prompts
//! - Binds shortcuts via `BindShortcuts` with an XDG Shortcuts Specification
//!   `preferred_trigger`
//! - Handles `Activated`, `ShortcutsChanged`, and `Session::Closed` signals
//! - Surfaces clear status when the user denies/cancels authorization or when the
//!   portal is unavailable on the active desktop/compositor.

use crate::domain::{
    GlobalHotkeyBackendKind, GlobalHotkeySpec, GlobalHotkeyState, GlobalHotkeyStatus,
};

/// Stable shortcut identifier registered with `org.freedesktop.portal.GlobalShortcuts`.
pub const PORTAL_SHORTCUT_ID: &str = "toggle-main-window";

/// Converts a domain-validated `GlobalHotkeySpec` into an XDG Shortcuts Specification
/// `preferred_trigger` string (e.g. `CmdOrCtrl+Shift+V` -> `CTRL+SHIFT+v`).
///
/// On Linux, `CmdOrCtrl` maps to `CTRL` to stay consistent with the X11 backend.
pub fn to_xdg_preferred_trigger(spec: &GlobalHotkeySpec) -> Option<String> {
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if spec.modifiers.cmd_or_ctrl || spec.modifiers.ctrl {
        parts.push("CTRL");
    }
    if spec.modifiers.alt {
        parts.push("ALT");
    }
    if spec.modifiers.shift {
        parts.push("SHIFT");
    }
    if parts.is_empty() {
        return None;
    }

    let lowered_letter;
    let key = match spec.key.as_str() {
        "Space" => "space",
        "Tab" => "Tab",
        "Enter" => "Return",
        "Escape" => "Escape",
        "Backspace" => "BackSpace",
        "Delete" => "Delete",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "Up" => "Up",
        "Down" => "Down",
        "Left" => "Left",
        "Right" => "Right",
        "Minus" => "minus",
        "Equal" => "equal",
        "Comma" => "comma",
        "Period" => "period",
        "Slash" => "slash",
        "Backslash" => "backslash",
        "Semicolon" => "semicolon",
        "Quote" => "apostrophe",
        "Backquote" => "grave",
        "BracketLeft" => "bracketleft",
        "BracketRight" => "bracketright",
        other if other.len() == 1 && other.as_bytes()[0].is_ascii_uppercase() => {
            lowered_letter = other.to_ascii_lowercase();
            lowered_letter.as_str()
        }
        other if other.len() == 1 && other.as_bytes()[0].is_ascii_digit() => other,
        other
            if other
                .strip_prefix('F')
                .and_then(|rest| rest.parse::<u8>().ok())
                .is_some_and(|n| (1..=12).contains(&n)) =>
        {
            other
        }
        _ => return None,
    };

    parts.push(key);
    Some(parts.join("+"))
}

/// Bound shortcut snapshot returned by the portal (`ListShortcuts`, `BindShortcuts`,
/// or `ShortcutsChanged`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PortalBoundShortcut {
    pub id: String,
    pub trigger_description: String,
}

/// Classified portal error used by both the real `ashpd` backend and cross-platform tests.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PortalErrorKind {
    Cancelled,
    Unsupported(String),
    Failed(String),
}

/// Returns `true` when a D-Bus / ZBus error message indicates that the session bus or
/// `org.freedesktop.portal.GlobalShortcuts` interface is unavailable on this desktop.
pub fn is_unsupported_dbus_error(message: &str) -> bool {
    const MARKERS: &[&str] = &[
        "ServiceUnknown",
        "NameHasNoOwner",
        "UnknownInterface",
        "UnknownObject",
        "UnknownMethod",
        "AccessDenied",
        "No such interface",
        "No such object",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "Failed to connect to bus",
    ];
    MARKERS.iter().any(|marker| message.contains(marker))
}

/// Extracts the active trigger description for `PORTAL_SHORTCUT_ID` if present and non-empty.
pub fn extract_bound_trigger(shortcuts: &[PortalBoundShortcut]) -> Option<String> {
    shortcuts
        .iter()
        .find(|item| item.id == PORTAL_SHORTCUT_ID)
        .map(|item| item.trigger_description.trim())
        .filter(|trigger| !trigger.is_empty())
        .map(str::to_owned)
}

/// Builds a `GlobalHotkeyStatus` for a classified portal error.
pub fn status_from_portal_error(error: PortalErrorKind) -> GlobalHotkeyStatus {
    match error {
        PortalErrorKind::Cancelled => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::PermissionDenied,
            active_trigger: None,
            detail: None,
        },
        PortalErrorKind::Unsupported(detail) => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Unsupported,
            active_trigger: None,
            detail: (!detail.trim().is_empty()).then_some(detail),
        },
        PortalErrorKind::Failed(detail) => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Failed,
            active_trigger: None,
            detail: (!detail.trim().is_empty()).then_some(detail),
        },
    }
}

/// Determines whether a `ShortcutsChanged` signal keeps the shortcut active or indicates
/// that the user unbound/removed it in system settings.
pub fn status_from_shortcuts_changed(shortcuts: &[PortalBoundShortcut]) -> GlobalHotkeyStatus {
    match extract_bound_trigger(shortcuts) {
        Some(trigger) => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Active,
            active_trigger: Some(trigger),
            detail: None,
        },
        None => GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::PermissionDenied,
            active_trigger: None,
            detail: None,
        },
    }
}

/// Returns `true` if an `Activated` signal belongs to the active session and our shortcut ID.
pub fn matches_activated_signal(
    active_session_path: &str,
    signal_session_path: &str,
    signal_shortcut_id: &str,
) -> bool {
    active_session_path == signal_session_path && signal_shortcut_id == PORTAL_SHORTCUT_ID
}

/// Pure, testable portal session coordinator mirroring the async `ashpd` loop.
///
/// Tracks the active session path, bound normalized hotkey, startup-vs-interactive
/// semantics, and status transitions so every edge case (startup reuse via
/// `ListShortcuts`, re-binding on change, retry after denial, disable/close,
/// signal filtering) is unit-tested on all platforms.
#[cfg(test)]
pub(crate) struct PortalSessionStateMachine<P> {
    portal: P,
    active_session: Option<String>,
    active_normalized: Option<String>,
    status: GlobalHotkeyStatus,
    startup_pending: bool,
}

#[cfg(test)]
pub(crate) trait FakePortalApi {
    fn create_session(&mut self) -> Result<String, PortalErrorKind>;
    fn list_shortcuts(
        &mut self,
        session: &str,
    ) -> Result<Vec<PortalBoundShortcut>, PortalErrorKind>;
    fn bind_shortcuts(
        &mut self,
        session: &str,
        id: &str,
        preferred_trigger: &str,
    ) -> Result<Vec<PortalBoundShortcut>, PortalErrorKind>;
    fn close_session(&mut self, session: &str);
}

#[cfg(test)]
impl<P: FakePortalApi> PortalSessionStateMachine<P> {
    pub fn new(portal: P) -> Self {
        Self {
            portal,
            active_session: None,
            active_normalized: None,
            status: GlobalHotkeyStatus {
                backend: GlobalHotkeyBackendKind::WaylandPortal,
                state: GlobalHotkeyState::Disabled,
                active_trigger: None,
                detail: None,
            },
            startup_pending: true,
        }
    }

    pub fn sync(&mut self, desired: Option<&str>) -> GlobalHotkeyStatus {
        let is_startup = std::mem::take(&mut self.startup_pending);
        let Some(raw) = desired else {
            if let Some(session) = self.active_session.take() {
                self.portal.close_session(&session);
            }
            self.active_normalized = None;
            self.status = GlobalHotkeyStatus {
                backend: GlobalHotkeyBackendKind::WaylandPortal,
                state: GlobalHotkeyState::Disabled,
                active_trigger: None,
                detail: None,
            };
            return self.status.clone();
        };

        let spec = match GlobalHotkeySpec::parse(raw) {
            Ok(spec) => spec,
            Err(error) => {
                self.status = status_from_portal_error(PortalErrorKind::Failed(error.message));
                return self.status.clone();
            }
        };
        let normalized = spec.normalized();
        let Some(preferred_trigger) = to_xdg_preferred_trigger(&spec) else {
            self.status = status_from_portal_error(PortalErrorKind::Failed(format!(
                "unsupported portal trigger for '{normalized}'"
            )));
            return self.status.clone();
        };

        // Already bound and active for the same shortcut on a non-interactive sync: no-op.
        if !is_startup
            && self.active_session.is_some()
            && self.status.state == GlobalHotkeyState::Active
            && self.active_normalized.as_deref() == Some(normalized.as_str())
        {
            return self.status.clone();
        }

        if let Some(old_session) = self.active_session.take() {
            self.portal.close_session(&old_session);
        }
        self.active_normalized = None;

        let session = match self.portal.create_session() {
            Ok(session) => session,
            Err(error) => {
                self.status = status_from_portal_error(error);
                return self.status.clone();
            }
        };

        // On startup restore, query ListShortcuts first so GNOME does not pop up an
        // authorization dialog on every launch when the shortcut is already bound.
        if is_startup
            && let Ok(existing) = self.portal.list_shortcuts(&session)
            && let Some(trigger) = extract_bound_trigger(&existing)
        {
            self.active_session = Some(session);
            self.active_normalized = Some(normalized);
            self.status = GlobalHotkeyStatus {
                backend: GlobalHotkeyBackendKind::WaylandPortal,
                state: GlobalHotkeyState::Active,
                active_trigger: Some(trigger),
                detail: None,
            };
            return self.status.clone();
        }

        match self
            .portal
            .bind_shortcuts(&session, PORTAL_SHORTCUT_ID, &preferred_trigger)
        {
            Ok(bound) => match extract_bound_trigger(&bound) {
                Some(trigger) => {
                    self.active_session = Some(session);
                    self.active_normalized = Some(normalized);
                    self.status = GlobalHotkeyStatus {
                        backend: GlobalHotkeyBackendKind::WaylandPortal,
                        state: GlobalHotkeyState::Active,
                        active_trigger: Some(trigger),
                        detail: None,
                    };
                }
                None => {
                    self.portal.close_session(&session);
                    self.status = GlobalHotkeyStatus {
                        backend: GlobalHotkeyBackendKind::WaylandPortal,
                        state: GlobalHotkeyState::PermissionDenied,
                        active_trigger: None,
                        detail: None,
                    };
                }
            },
            Err(error) => {
                self.portal.close_session(&session);
                self.status = status_from_portal_error(error);
            }
        }
        self.status.clone()
    }

    pub fn handle_activated(&self, session_path: &str, shortcut_id: &str) -> bool {
        self.active_session
            .as_deref()
            .is_some_and(|active| matches_activated_signal(active, session_path, shortcut_id))
    }

    pub fn handle_shortcuts_changed(
        &mut self,
        session_path: &str,
        shortcuts: &[PortalBoundShortcut],
    ) -> Option<GlobalHotkeyStatus> {
        if self.active_session.as_deref() != Some(session_path) {
            return None;
        }
        let next = status_from_shortcuts_changed(shortcuts);
        if next.state != GlobalHotkeyState::Active {
            self.active_normalized = None;
        }
        self.status = next.clone();
        Some(next)
    }

    pub fn handle_session_closed(&mut self, session_path: &str) -> Option<GlobalHotkeyStatus> {
        if self.active_session.as_deref() != Some(session_path) {
            return None;
        }
        self.active_session = None;
        self.active_normalized = None;
        self.status = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Disabled,
            active_trigger: None,
            detail: None,
        };
        Some(self.status.clone())
    }
}

#[cfg(target_os = "linux")]
mod linux_portal {
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    use ashpd::desktop::{
        CreateSessionOptions, ResponseError, Session,
        global_shortcuts::{
            BindShortcutsOptions, GlobalShortcuts, ListShortcutsOptions, NewShortcut, Shortcut,
        },
    };
    use futures::StreamExt as _;
    use tokio::sync::mpsc as tokio_mpsc;

    use super::*;

    const CLOSE_TIMEOUT: Duration = Duration::from_millis(500);

    #[derive(Debug)]
    enum PortalCommand {
        Sync(Option<String>),
        Shutdown,
    }

    enum ActiveSessionExit {
        NextCommand(PortalCommand),
        ClosedByCompositor,
        StreamEnded,
    }

    fn classify_ashpd_error(error: &ashpd::Error) -> PortalErrorKind {
        match error {
            ashpd::Error::Portal(ashpd::PortalError::NotAllowed(reason))
                if reason.to_ascii_lowercase().contains("app id") =>
            {
                PortalErrorKind::Failed(format!("{reason}. Install Verge for this user or use the system package, then restart Verge."))
            }
            ashpd::Error::Response(ResponseError::Cancelled)
            | ashpd::Error::Portal(ashpd::PortalError::Cancelled(_))
            | ashpd::Error::Portal(ashpd::PortalError::NotAllowed(_)) => PortalErrorKind::Cancelled,
            ashpd::Error::PortalNotFound(_) => PortalErrorKind::Unsupported(error.to_string()),
            ashpd::Error::Zbus(zbus_error) => {
                let text = zbus_error.to_string();
                if is_unsupported_dbus_error(&text) {
                    PortalErrorKind::Unsupported(text)
                } else {
                    PortalErrorKind::Failed(text)
                }
            }
            other => PortalErrorKind::Failed(other.to_string()),
        }
    }

    fn convert_shortcuts(shortcuts: &[Shortcut]) -> Vec<PortalBoundShortcut> {
        shortcuts
            .iter()
            .map(|shortcut| PortalBoundShortcut {
                id: shortcut.id().to_owned(),
                trigger_description: shortcut.trigger_description().to_owned(),
            })
            .collect()
    }

    fn session_object_path(session: &Session<GlobalShortcuts>) -> Option<String> {
        serde_json::to_value(session)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
    }

    async fn close_session_bounded(session: Session<GlobalShortcuts>) {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, session.close()).await;
    }

    fn shortcut_description() -> String {
        format!(
            "Show or hide {}",
            crate::identity::AppChannel::current().name()
        )
    }

    async fn wait_on_active_session<S1, S2>(
        session: &Session<GlobalShortcuts>,
        session_path: &str,
        activated: &mut S1,
        shortcuts_changed: &mut S2,
        cmd_rx: &mut tokio_mpsc::UnboundedReceiver<PortalCommand>,
        on_pressed: &dyn Fn(),
        on_status: &dyn Fn(GlobalHotkeyStatus),
    ) -> ActiveSessionExit
    where
        S1: futures::Stream<Item = ashpd::desktop::global_shortcuts::Activated> + Unpin,
        S2: futures::Stream<Item = ashpd::desktop::global_shortcuts::ShortcutsChanged> + Unpin,
    {
        let mut closed = session.receive_closed().await.ok().map(Box::pin);
        loop {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    return ActiveSessionExit::NextCommand(cmd.unwrap_or(PortalCommand::Shutdown));
                }
                maybe_activated = activated.next() => {
                    match maybe_activated {
                        Some(event) => {
                            if matches_activated_signal(
                                session_path,
                                event.session_handle().as_str(),
                                event.shortcut_id(),
                            ) {
                                on_pressed();
                            }
                        }
                        None => return ActiveSessionExit::StreamEnded,
                    }
                }
                maybe_changed = shortcuts_changed.next() => {
                    match maybe_changed {
                        Some(event) => {
                            if event.session_handle().as_str() == session_path {
                                let bound = convert_shortcuts(event.shortcuts());
                                on_status(status_from_shortcuts_changed(&bound));
                            }
                        }
                        None => return ActiveSessionExit::StreamEnded,
                    }
                }
                maybe_closed = async {
                    match closed.as_mut() {
                        Some(stream) => stream.next().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if maybe_closed.is_some() {
                        return ActiveSessionExit::ClosedByCompositor;
                    }
                }
            }
        }
    }

    async fn run_portal_async(
        mut cmd_rx: tokio_mpsc::UnboundedReceiver<PortalCommand>,
        on_pressed: &dyn Fn(),
        on_status: &dyn Fn(GlobalHotkeyStatus),
    ) {
        let mut startup_pending = true;
        let mut registered = false;
        let mut pending_cmd: Option<PortalCommand> = None;

        loop {
            let cmd = match pending_cmd.take() {
                Some(cmd) => cmd,
                None => match cmd_rx.recv().await {
                    Some(cmd) => cmd,
                    None => break,
                },
            };

            let desired = match cmd {
                PortalCommand::Shutdown => break,
                PortalCommand::Sync(desired) => desired,
            };

            let is_startup = std::mem::take(&mut startup_pending);
            let Some(raw) = desired else {
                on_status(GlobalHotkeyStatus {
                    backend: GlobalHotkeyBackendKind::WaylandPortal,
                    state: GlobalHotkeyState::Disabled,
                    active_trigger: None,
                    detail: None,
                });
                continue;
            };

            let spec = match GlobalHotkeySpec::parse(&raw) {
                Ok(spec) => spec,
                Err(error) => {
                    on_status(status_from_portal_error(PortalErrorKind::Failed(
                        error.message,
                    )));
                    continue;
                }
            };
            let normalized = spec.normalized();
            let Some(preferred_trigger) = to_xdg_preferred_trigger(&spec) else {
                on_status(status_from_portal_error(PortalErrorKind::Failed(format!(
                    "unsupported portal trigger for '{normalized}'"
                ))));
                continue;
            };

            on_status(GlobalHotkeyStatus {
                backend: GlobalHotkeyBackendKind::WaylandPortal,
                state: GlobalHotkeyState::PendingAuthorization,
                active_trigger: None,
                detail: None,
            });

            // Register before the first desktop portal call on ashpd's shared bus
            // connection. Older portals and already-identified processes can still
            // create a session without the host registry.
            if !registered {
                let id = ashpd::AppID::try_from("com.zzzgydi.verge").expect("valid desktop ID");
                registered = ashpd::register_host_app(id).await.is_ok();
            }
            let portal = match GlobalShortcuts::new().await {
                Ok(portal) => portal,
                Err(error) => {
                    on_status(status_from_portal_error(classify_ashpd_error(&error)));
                    continue;
                }
            };

            let mut activated = match portal.receive_activated().await {
                Ok(stream) => Box::pin(stream),
                Err(error) => {
                    on_status(status_from_portal_error(classify_ashpd_error(&error)));
                    continue;
                }
            };
            let mut shortcuts_changed = match portal.receive_shortcuts_changed().await {
                Ok(stream) => Box::pin(stream),
                Err(error) => {
                    on_status(status_from_portal_error(classify_ashpd_error(&error)));
                    continue;
                }
            };

            let session = match portal.create_session(CreateSessionOptions::default()).await {
                Ok(session) => session,
                Err(error) => {
                    on_status(status_from_portal_error(classify_ashpd_error(&error)));
                    continue;
                }
            };
            let Some(session_path) = session_object_path(&session) else {
                close_session_bounded(session).await;
                on_status(status_from_portal_error(PortalErrorKind::Failed(
                    "failed to resolve GlobalShortcuts session object path".into(),
                )));
                continue;
            };

            let mut active_trigger = if is_startup
                && let Ok(request) = portal
                    .list_shortcuts(&session, ListShortcutsOptions::default())
                    .await
                && let Ok(listed) = request.response()
            {
                let bound = convert_shortcuts(listed.shortcuts());
                extract_bound_trigger(&bound)
            } else {
                None
            };

            if active_trigger.is_none() {
                let shortcut = NewShortcut::new(PORTAL_SHORTCUT_ID, shortcut_description())
                    .preferred_trigger(preferred_trigger.as_str());
                let bind_outcome = {
                    let shortcuts = [shortcut];
                    tokio::select! {
                        result = portal.bind_shortcuts(&session, &shortcuts, None, BindShortcutsOptions::default()) => Ok(result),
                        next_cmd = cmd_rx.recv() => Err(next_cmd.unwrap_or(PortalCommand::Shutdown)),
                    }
                };
                match bind_outcome {
                    Err(next_cmd) => {
                        close_session_bounded(session).await;
                        pending_cmd = Some(next_cmd);
                        continue;
                    }
                    Ok(Err(error)) => {
                        close_session_bounded(session).await;
                        on_status(status_from_portal_error(classify_ashpd_error(&error)));
                        continue;
                    }
                    Ok(Ok(request)) => match request.response() {
                        Ok(bound_resp) => {
                            let bound = convert_shortcuts(bound_resp.shortcuts());
                            match extract_bound_trigger(&bound) {
                                Some(trigger) => active_trigger = Some(trigger),
                                None => {
                                    close_session_bounded(session).await;
                                    on_status(GlobalHotkeyStatus {
                                        backend: GlobalHotkeyBackendKind::WaylandPortal,
                                        state: GlobalHotkeyState::PermissionDenied,
                                        active_trigger: None,
                                        detail: None,
                                    });
                                    continue;
                                }
                            }
                        }
                        Err(error) => {
                            close_session_bounded(session).await;
                            on_status(status_from_portal_error(classify_ashpd_error(&error)));
                            continue;
                        }
                    },
                }
            }

            on_status(GlobalHotkeyStatus {
                backend: GlobalHotkeyBackendKind::WaylandPortal,
                state: GlobalHotkeyState::Active,
                active_trigger,
                detail: None,
            });

            let exit = wait_on_active_session(
                &session,
                &session_path,
                &mut activated,
                &mut shortcuts_changed,
                &mut cmd_rx,
                on_pressed,
                on_status,
            )
            .await;

            close_session_bounded(session).await;

            match exit {
                ActiveSessionExit::NextCommand(next_cmd) => {
                    pending_cmd = Some(next_cmd);
                }
                ActiveSessionExit::ClosedByCompositor | ActiveSessionExit::StreamEnded => {
                    on_status(GlobalHotkeyStatus {
                        backend: GlobalHotkeyBackendKind::WaylandPortal,
                        state: GlobalHotkeyState::Disabled,
                        active_trigger: None,
                        detail: None,
                    });
                }
            }
        }
    }

    /// Runs the Wayland XDG GlobalShortcuts portal loop until `shutdown` fires.
    ///
    /// Spawns a single-threaded Tokio worker for session D-Bus communication and
    /// blocks the caller until `shutdown` receives a signal, then cleanly closes
    /// any active portal session before returning.
    pub fn run_wayland_portal_loop(
        hotkey_sync: Receiver<Option<String>>,
        shutdown: Receiver<()>,
        on_pressed: impl Fn() + Send + 'static,
        on_status: impl Fn(GlobalHotkeyStatus) + Send + 'static,
    ) {
        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel::<PortalCommand>();

        let sync_tx = cmd_tx.clone();
        std::thread::Builder::new()
            .name("verge-portal-hotkey-sync".into())
            .spawn(move || {
                while let Ok(desired) = hotkey_sync.recv() {
                    if sync_tx.send(PortalCommand::Sync(desired)).is_err() {
                        break;
                    }
                }
            })
            .ok();

        let worker = std::thread::Builder::new()
            .name("verge-portal-hotkey".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(error) => {
                        on_status(status_from_portal_error(PortalErrorKind::Failed(format!(
                            "failed to start portal runtime: {error}"
                        ))));
                        return;
                    }
                };
                runtime.block_on(run_portal_async(cmd_rx, &on_pressed, &on_status));
            })
            .ok();

        let _ = shutdown.recv();
        let _ = cmd_tx.send(PortalCommand::Shutdown);
        if let Some(handle) = worker {
            let _ = handle.join();
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_portal::run_wayland_portal_loop;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::GLOBAL_HOTKEY_NAMED_KEYS;

    #[test]
    fn converts_every_domain_accepted_hotkey_to_xdg_preferred_trigger() {
        assert_eq!(
            to_xdg_preferred_trigger(&GlobalHotkeySpec::parse("CmdOrCtrl+Shift+V").unwrap())
                .as_deref(),
            Some("CTRL+SHIFT+v")
        );
        assert_eq!(
            to_xdg_preferred_trigger(&GlobalHotkeySpec::parse("Alt+F5").unwrap()).as_deref(),
            Some("ALT+F5")
        );
        assert_eq!(
            to_xdg_preferred_trigger(&GlobalHotkeySpec::parse("Ctrl+Alt+Enter").unwrap())
                .as_deref(),
            Some("CTRL+ALT+Return")
        );
        assert_eq!(
            to_xdg_preferred_trigger(&GlobalHotkeySpec::parse("CmdOrCtrl+Ctrl+Space").unwrap())
                .as_deref(),
            Some("CTRL+space")
        );
        assert_eq!(
            to_xdg_preferred_trigger(&GlobalHotkeySpec::parse("Shift+PageUp").unwrap()).as_deref(),
            Some("SHIFT+Page_Up")
        );

        for key in GLOBAL_HOTKEY_NAMED_KEYS
            .iter()
            .map(|name| (*name).to_owned())
            .chain(('A'..='Z').map(|letter| letter.to_string()))
            .chain(('0'..='9').map(|digit| digit.to_string()))
            .chain((1..=12).map(|number| format!("F{number}")))
        {
            let spec = GlobalHotkeySpec::parse(&format!("CmdOrCtrl+{key}")).unwrap();
            let trigger = to_xdg_preferred_trigger(&spec).unwrap_or_else(|| {
                panic!("domain-accepted hotkey {spec:?} must map to an XDG preferred_trigger")
            });
            assert!(
                trigger.starts_with("CTRL+"),
                "unexpected trigger format for {key}: {trigger}"
            );
        }
    }

    #[test]
    fn classifies_unsupported_dbus_error_messages() {
        assert!(is_unsupported_dbus_error(
            "org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided"
        ));
        assert!(is_unsupported_dbus_error(
            "org.freedesktop.DBus.Error.InvalidArgs: No such interface 'org.freedesktop.portal.GlobalShortcuts'"
        ));
        assert!(is_unsupported_dbus_error(
            "Failed to connect to bus: DBUS_SESSION_BUS_ADDRESS not set"
        ));
        assert!(!is_unsupported_dbus_error("unexpected portal timeout"));
    }

    #[derive(Default)]
    struct MockPortal {
        next_id: usize,
        listed: Vec<PortalBoundShortcut>,
        bind_result: Option<Result<Vec<PortalBoundShortcut>, PortalErrorKind>>,
        create_error: Option<PortalErrorKind>,
        calls: Vec<String>,
    }

    impl FakePortalApi for MockPortal {
        fn create_session(&mut self) -> Result<String, PortalErrorKind> {
            self.calls.push("create_session".into());
            if let Some(err) = self.create_error.clone() {
                return Err(err);
            }
            self.next_id += 1;
            Ok(format!(
                "/org/freedesktop/portal/desktop/session/test/{}",
                self.next_id
            ))
        }

        fn list_shortcuts(
            &mut self,
            session: &str,
        ) -> Result<Vec<PortalBoundShortcut>, PortalErrorKind> {
            self.calls.push(format!("list_shortcuts:{session}"));
            Ok(self.listed.clone())
        }

        fn bind_shortcuts(
            &mut self,
            session: &str,
            id: &str,
            preferred_trigger: &str,
        ) -> Result<Vec<PortalBoundShortcut>, PortalErrorKind> {
            self.calls
                .push(format!("bind_shortcuts:{session}:{id}:{preferred_trigger}"));
            self.bind_result.clone().unwrap_or_else(|| {
                Ok(vec![PortalBoundShortcut {
                    id: id.to_owned(),
                    trigger_description: preferred_trigger.to_owned(),
                }])
            })
        }

        fn close_session(&mut self, session: &str) {
            self.calls.push(format!("close_session:{session}"));
        }
    }

    #[test]
    fn startup_none_does_not_open_portal_session() {
        let mut sm = PortalSessionStateMachine::new(MockPortal::default());
        let status = sm.sync(None);
        assert_eq!(status.state, GlobalHotkeyState::Disabled);
        assert!(sm.portal.calls.is_empty());
    }

    #[test]
    fn startup_reuses_existing_list_shortcuts_without_calling_bind() {
        let portal = MockPortal {
            listed: vec![PortalBoundShortcut {
                id: PORTAL_SHORTCUT_ID.into(),
                trigger_description: "Ctrl+Shift+V".into(),
            }],
            ..Default::default()
        };
        let mut sm = PortalSessionStateMachine::new(portal);
        let status = sm.sync(Some("CmdOrCtrl+Shift+V"));
        assert_eq!(status.state, GlobalHotkeyState::Active);
        assert_eq!(status.active_trigger.as_deref(), Some("Ctrl+Shift+V"));
        assert!(
            !sm.portal
                .calls
                .iter()
                .any(|call| call.starts_with("bind_shortcuts:")),
            "startup with already-bound shortcut must not call BindShortcuts"
        );
        assert!(sm.handle_activated(
            "/org/freedesktop/portal/desktop/session/test/1",
            PORTAL_SHORTCUT_ID
        ));
        assert!(!sm.handle_activated(
            "/org/freedesktop/portal/desktop/session/test/999",
            PORTAL_SHORTCUT_ID
        ));
        assert!(!sm.handle_activated(
            "/org/freedesktop/portal/desktop/session/test/1",
            "other-shortcut"
        ));
    }

    #[test]
    fn bind_denial_and_retry_and_rebind_and_disable_flow() {
        let mut sm = PortalSessionStateMachine::new(MockPortal {
            bind_result: Some(Err(PortalErrorKind::Cancelled)),
            ..Default::default()
        });
        // Startup None -> interactive save -> user cancels dialog
        assert_eq!(sm.sync(None).state, GlobalHotkeyState::Disabled);
        let denied = sm.sync(Some("CmdOrCtrl+Shift+V"));
        assert_eq!(denied.state, GlobalHotkeyState::PermissionDenied);
        assert!(sm.active_session.is_none());

        // User retries same hotkey and approves
        sm.portal.bind_result = Some(Ok(vec![PortalBoundShortcut {
            id: PORTAL_SHORTCUT_ID.into(),
            trigger_description: "Ctrl+Shift+V".into(),
        }]));
        let active = sm.sync(Some("CmdOrCtrl+Shift+V"));
        assert_eq!(active.state, GlobalHotkeyState::Active);
        assert_eq!(active.active_trigger.as_deref(), Some("Ctrl+Shift+V"));

        // User updates trigger via GNOME Settings (ShortcutsChanged)
        let changed = sm
            .handle_shortcuts_changed(
                "/org/freedesktop/portal/desktop/session/test/2",
                &[PortalBoundShortcut {
                    id: PORTAL_SHORTCUT_ID.into(),
                    trigger_description: "Super+Alt+V".into(),
                }],
            )
            .unwrap();
        assert_eq!(changed.state, GlobalHotkeyState::Active);
        assert_eq!(changed.active_trigger.as_deref(), Some("Super+Alt+V"));

        // User disables hotkey -> closes session
        let disabled = sm.sync(None);
        assert_eq!(disabled.state, GlobalHotkeyState::Disabled);
        assert!(
            sm.portal.calls.last().is_some_and(
                |c| c == "close_session:/org/freedesktop/portal/desktop/session/test/2"
            )
        );
    }

    #[test]
    fn empty_trigger_after_bind_reports_permission_denied_and_closes_session() {
        let mut sm = PortalSessionStateMachine::new(MockPortal {
            bind_result: Some(Ok(vec![PortalBoundShortcut {
                id: PORTAL_SHORTCUT_ID.into(),
                trigger_description: "   ".into(),
            }])),
            ..Default::default()
        });
        let status = sm.sync(Some("Alt+F5"));
        assert_eq!(status.state, GlobalHotkeyState::PermissionDenied);
        assert!(sm.active_session.is_none());
        assert!(
            sm.portal
                .calls
                .iter()
                .any(|call| call.starts_with("close_session:"))
        );
    }

    #[test]
    fn unsupported_portal_reports_clear_unsupported_state() {
        let mut sm = PortalSessionStateMachine::new(MockPortal {
            create_error: Some(PortalErrorKind::Unsupported(
                "Portal org.freedesktop.portal.GlobalShortcuts not found".into(),
            )),
            ..Default::default()
        });
        let status = sm.sync(Some("CmdOrCtrl+Shift+V"));
        assert_eq!(status.state, GlobalHotkeyState::Unsupported);
        assert!(
            status
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("GlobalShortcuts"))
        );
    }

    #[test]
    fn session_closed_signal_resets_active_session() {
        let mut sm = PortalSessionStateMachine::new(MockPortal::default());
        assert_eq!(sm.sync(Some("Alt+F5")).state, GlobalHotkeyState::Active);
        assert!(sm.handle_session_closed("/other/session").is_none());
        let closed = sm
            .handle_session_closed("/org/freedesktop/portal/desktop/session/test/1")
            .unwrap();
        assert_eq!(closed.state, GlobalHotkeyState::Disabled);
        assert!(sm.active_session.is_none());
    }
}
