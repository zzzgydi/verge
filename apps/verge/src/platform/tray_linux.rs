//! Native Linux system tray via freedesktop / KDE StatusNotifierItem (`ksni` over D-Bus)
//! with clipboard support via `wl-copy` / `xclip` / `xsel`.

use std::{
    io::Write as _,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};

use crate::domain::{AppError, ErrorCode, ProfileId, ProxyGroup, RunMode};
use crate::i18n::{Lang, tr};

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/tray-logo.png");
const SYSTEM_PROXY_ICON_PNG: &[u8] =
    include_bytes!("../../../../assets/icons/tray/system-proxy.png");
const TUN_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/tray/tun.png");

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

type CommandCallback = Arc<dyn Fn(TrayCommand) + Send + Sync + 'static>;

struct VergeLinuxTray {
    snapshot: TraySnapshot,
    callback: CommandCallback,
    next_proxy_request: Arc<AtomicU64>,
    normal_icon: Vec<ksni::Icon>,
    proxy_icon: Vec<ksni::Icon>,
    tun_icon: Vec<ksni::Icon>,
}

fn escape_label(text: &str) -> String {
    text.replace('_', "__")
}

fn decode_png_ksni(png_bytes: &[u8]) -> Vec<ksni::Icon> {
    let Ok(img) = image::load_from_memory(png_bytes) else {
        return Vec::new();
    };
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut argb = Vec::with_capacity((width * height * 4) as usize);
    for px in rgba.as_raw().chunks_exact(4) {
        argb.push(px[3]);
        argb.push(px[0]);
        argb.push(px[1]);
        argb.push(px[2]);
    }
    vec![ksni::Icon {
        width: width as i32,
        height: height as i32,
        data: argb,
    }]
}

impl ksni::Tray for VergeLinuxTray {
    fn id(&self) -> String {
        format!("verge-{}", crate::identity::AppChannel::current().id())
    }

    fn title(&self) -> String {
        crate::identity::AppChannel::current().name().to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        match self.snapshot.indicator {
            TrayIndicator::None => self.normal_icon.clone(),
            TrayIndicator::SystemProxy => self.proxy_icon.clone(),
            TrayIndicator::Tun => self.tun_icon.clone(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.callback)(TrayCommand::ShowMainWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let state = &self.snapshot.menu;
        let lang = Lang::from_code(&state.language);
        let mut items: Vec<MenuItem<Self>> = Vec::new();

        items.push(
            StandardItem {
                label: escape_label(tr(lang, "tray.show")),
                activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::ShowMainWindow)),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        let sp_enabled = state.system_proxy_enabled;
        let next_req_counter = Arc::clone(&self.next_proxy_request);
        items.push(
            CheckmarkItem {
                label: escape_label(tr(lang, "tray.system_proxy")),
                checked: sp_enabled,
                enabled: sp_enabled || state.can_enable_system_proxy,
                activate: Box::new(move |this: &mut Self| {
                    let req_id = next_req_counter.fetch_add(1, Ordering::Relaxed);
                    (this.callback)(TrayCommand::SetSystemProxy {
                        enabled: !sp_enabled,
                        request_id: req_id,
                    });
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: escape_label(tr(lang, "tray.copy_env")),
                enabled: state.proxy_env_command.is_some(),
                activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::CopyProxyEnv)),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);

        // Mode submenu
        let mode_items: Vec<MenuItem<Self>> = [
            (RunMode::Rule, "tray.mode.rule"),
            (RunMode::Global, "tray.mode.global"),
            (RunMode::Direct, "tray.mode.direct"),
        ]
        .into_iter()
        .map(|(mode, key)| {
            CheckmarkItem {
                label: escape_label(tr(lang, key)),
                checked: state.mode == Some(mode),
                enabled: state.mode.is_some(),
                activate: Box::new(move |this: &mut Self| {
                    (this.callback)(TrayCommand::SetMode(mode));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect();
        items.push(
            SubMenu {
                label: escape_label(tr(lang, "tray.outbound_mode")),
                submenu: mode_items,
                ..Default::default()
            }
            .into(),
        );

        // Profiles submenu
        if !state.profiles.is_empty() {
            let mut profile_items: Vec<MenuItem<Self>> = state
                .profiles
                .iter()
                .map(|(pid, name)| {
                    let id = pid.clone();
                    let checked = state.selected_profile.as_ref() == Some(pid);
                    CheckmarkItem {
                        label: escape_label(name),
                        checked,
                        activate: Box::new(move |this: &mut Self| {
                            (this.callback)(TrayCommand::SelectProfile(id.clone()));
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect();
            if state.can_update_profile {
                profile_items.push(MenuItem::Separator);
                profile_items.push(
                    StandardItem {
                        label: escape_label(tr(lang, "tray.update_profile")),
                        activate: Box::new(|this: &mut Self| {
                            (this.callback)(TrayCommand::UpdateCurrentProfile);
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            items.push(
                SubMenu {
                    label: escape_label(tr(lang, "tray.profiles")),
                    submenu: profile_items,
                    ..Default::default()
                }
                .into(),
            );
        }

        // Proxy groups submenu (matches macOS mode filtering & selectable group kinds)
        let member_items = |group: &ProxyGroup| -> Vec<MenuItem<Self>> {
            let group_name = group.name.clone();
            let selectable = matches!(group.kind.as_str(), "Selector" | "URLTest" | "Fallback");
            group
                .members
                .iter()
                .map(|member| {
                    let g = group_name.clone();
                    let m = member.clone();
                    let checked = group.selected.as_deref() == Some(member.as_str());
                    CheckmarkItem {
                        label: escape_label(member),
                        checked,
                        enabled: selectable,
                        activate: Box::new(move |this: &mut Self| {
                            (this.callback)(TrayCommand::SelectProxy {
                                group: g.clone(),
                                proxy: m.clone(),
                            });
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect()
        };
        let proxy_items: Vec<MenuItem<Self>> = match state.mode {
            Some(RunMode::Global) => state
                .groups
                .iter()
                .find(|g| g.name == "GLOBAL")
                .map(member_items)
                .unwrap_or_default(),
            Some(RunMode::Rule) => state
                .groups
                .iter()
                .filter(|g| g.name != "GLOBAL")
                .map(|group| {
                    let title = group.selected.as_ref().map_or_else(
                        || group.name.clone(),
                        |selected| format!("{} · {selected}", group.name),
                    );
                    SubMenu {
                        label: escape_label(&title),
                        submenu: member_items(group),
                        ..Default::default()
                    }
                    .into()
                })
                .collect(),
            _ => Vec::new(),
        };
        if !proxy_items.is_empty() {
            items.push(
                SubMenu {
                    label: escape_label(tr(lang, "tray.proxies")),
                    submenu: proxy_items,
                    ..Default::default()
                }
                .into(),
            );
        }

        // MitM submenu
        let mut mitm_items: Vec<MenuItem<Self>> = Vec::new();
        if state.mitm_running {
            mitm_items.push(
                StandardItem {
                    label: escape_label(tr(lang, "tray.mitm.stop")),
                    activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::StopMitm)),
                    ..Default::default()
                }
                .into(),
            );
            let paused = state.mitm_paused;
            mitm_items.push(
                CheckmarkItem {
                    label: escape_label(if paused {
                        tr(lang, "tray.mitm.resume")
                    } else {
                        tr(lang, "tray.mitm.pause")
                    }),
                    checked: paused,
                    activate: Box::new(move |this: &mut Self| {
                        (this.callback)(TrayCommand::SetMitmPaused { paused: !paused });
                    }),
                    ..Default::default()
                }
                .into(),
            );
        } else {
            mitm_items.push(
                StandardItem {
                    label: escape_label(tr(lang, "tray.mitm.start")),
                    enabled: state.can_start_mitm,
                    activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::StartMitm)),
                    ..Default::default()
                }
                .into(),
            );
        }
        mitm_items.push(
            StandardItem {
                label: escape_label(tr(lang, "tray.mitm.open")),
                activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::OpenMitmPage)),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            SubMenu {
                label: escape_label(tr(lang, "tray.mitm")),
                submenu: mitm_items,
                ..Default::default()
            }
            .into(),
        );

        // Open directories
        let dir_items: Vec<MenuItem<Self>> = [
            (TrayDirectory::Data, "tray.directory.data"),
            (TrayDirectory::Profiles, "tray.directory.profiles"),
            (TrayDirectory::Logs, "tray.directory.logs"),
        ]
        .into_iter()
        .map(|(dir, key)| {
            StandardItem {
                label: escape_label(tr(lang, key)),
                activate: Box::new(move |this: &mut Self| {
                    (this.callback)(TrayCommand::OpenDirectory(dir));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect();
        items.push(
            SubMenu {
                label: escape_label(tr(lang, "tray.open_directory")),
                submenu: dir_items,
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: escape_label(tr(lang, "tray.restart_core")),
                activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::RestartCore)),
                ..Default::default()
            }
            .into(),
        );
        if state.can_restart_application {
            items.push(
                StandardItem {
                    label: escape_label(tr(lang, "tray.restart_app")),
                    activate: Box::new(|this: &mut Self| {
                        (this.callback)(TrayCommand::RestartApplication);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: escape_label(tr(lang, "tray.quit")),
                activate: Box::new(|this: &mut Self| (this.callback)(TrayCommand::Quit)),
                ..Default::default()
            }
            .into(),
        );

        items
    }
}

struct DispatchState {
    latest: Option<TraySnapshot>,
    closed: bool,
}

struct LinuxTrayDispatch {
    state: Mutex<DispatchState>,
    wake: std::sync::Condvar,
}

pub struct TrayService {
    dispatch: Arc<LinuxTrayDispatch>,
    shutdown_done: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl TrayService {
    pub fn new() -> Result<Self, AppError> {
        Ok(Self {
            dispatch: Arc::new(LinuxTrayDispatch {
                state: Mutex::new(DispatchState {
                    latest: None,
                    closed: false,
                }),
                wake: std::sync::Condvar::new(),
            }),
            shutdown_done: Mutex::new(None),
        })
    }

    pub fn bind(self, on_command: impl Fn(TrayCommand) + Send + Sync + 'static) -> Arc<Self> {
        let tray = VergeLinuxTray {
            snapshot: TraySnapshot::default(),
            callback: Arc::new(on_command),
            next_proxy_request: Arc::new(AtomicU64::new(1)),
            normal_icon: decode_png_ksni(TRAY_ICON_PNG),
            proxy_icon: decode_png_ksni(SYSTEM_PROXY_ICON_PNG),
            tun_icon: decode_png_ksni(TUN_ICON_PNG),
        };
        let handle: Option<Handle<VergeLinuxTray>> =
            match tray.assume_sni_available(true).spawn() {
                Ok(handle) => Some(handle),
                Err(error) => {
                    eprintln!("[verge] Linux StatusNotifierItem tray unavailable: {error}");
                    None
                }
            };
        if let Some(handle) = handle {
            let dispatch = Arc::clone(&self.dispatch);
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("verge-linux-tray".into())
                .spawn(move || {
                    let mut guard = dispatch.state.lock().unwrap();
                    loop {
                        while guard.latest.is_none() && !guard.closed {
                            guard = dispatch.wake.wait(guard).unwrap();
                        }
                        if guard.closed {
                            break;
                        }
                        let Some(snapshot) = guard.latest.take() else {
                            continue;
                        };
                        drop(guard);
                        let _ = handle.update(move |tray| {
                            tray.snapshot = snapshot;
                        });
                        guard = dispatch.state.lock().unwrap();
                    }
                    drop(guard);
                    handle.shutdown().wait();
                    let _ = done_tx.send(());
                })
                .is_ok()
            {
                *self.shutdown_done.lock().unwrap() = Some(done_rx);
            }
        }
        Arc::new(self)
    }

    pub fn write_clipboard_text(text: &str) -> Result<(), AppError> {
        let candidates: &[(&str, &[&str])] = &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ];
        let mut last_error = String::new();
        for (program, args) in candidates {
            match Command::new(program)
                .args(*args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(text.as_bytes());
                    }
                    if child.wait().is_ok_and(|status| status.success()) {
                        return Ok(());
                    }
                    last_error = format!("{program} exited with non-zero status");
                }
                Err(error) => {
                    last_error = format!("{program}: {error}");
                }
            }
        }
        Err(AppError::new(
            ErrorCode::PlatformFailed,
            format!(
                "clipboard tool unavailable (tried wl-copy, xclip, xsel): {last_error}"
            ),
        ))
    }
}

#[derive(Clone)]
pub struct TrayUpdateSender {
    tray: Arc<TrayService>,
}

impl TrayUpdateSender {
    pub fn new(tray: Arc<TrayService>) -> Self {
        Self { tray }
    }

    pub fn send(&self, snapshot: TraySnapshot) {
        let mut guard = self.tray.dispatch.state.lock().unwrap();
        if guard.closed {
            return;
        }
        guard.latest = Some(snapshot);
        self.tray.dispatch.wake.notify_one();
    }

    pub fn begin_shutdown(&self) {
        {
            let mut guard = self.tray.dispatch.state.lock().unwrap();
            guard.closed = true;
            self.tray.dispatch.wake.notify_all();
        }
        // Bound tray teardown wait so a stalled D-Bus watcher can never block
        // backend.shutdown() (system proxy restoration and Mihomo core stop).
        if let Some(done_rx) = self.tray.shutdown_done.lock().unwrap().take() {
            let _ = done_rx.recv_timeout(std::time::Duration::from_millis(500));
        }
    }
}
