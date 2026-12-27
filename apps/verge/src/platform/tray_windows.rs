//! Native Windows system tray (`Shell_NotifyIconW` + Win32 popup menu)
//! combined with the daemon's Win32 message loop for global hotkeys and
//! clipboard access.

use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt as _,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc::Receiver,
    },
};

use crate::domain::{AppError, ErrorCode, ProfileId, ProxyGroup, RunMode};
use crate::i18n::{Lang, tr};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    },
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Threading::SetProcessShutdownParameters,
    },
    UI::{
        HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi,
            SetThreadDpiAwarenessContext,
        },
        Shell::{
            NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_STATE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
            NIM_MODIFY, NIS_HIDDEN, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
            DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
            GetSystemMetrics, HICON, HMENU, HWND_MESSAGE, ICONINFO, IDI_APPLICATION, LoadIconW,
            MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
            PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
            SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
            TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY,
            WM_DPICHANGED, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
            WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        },
    },
};

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_APP_UPDATE_TRAY: u32 = WM_APP + 2;
const WM_APP_SYNC_HOTKEY: u32 = WM_APP + 3;
const WM_APP_BALLOON: u32 = WM_APP + 4;
const TRAY_UID: u32 = 1;
const CF_UNICODETEXT: u32 = 13;
const DAEMON_SHUTDOWN_LEVEL: u32 = 0x03FF;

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
type SessionEndCallback = Arc<dyn Fn() + Send + Sync + 'static>;

struct TrayRuntime {
    snapshot: Mutex<TraySnapshot>,
    callback: Mutex<Option<CommandCallback>>,
    session_end: Mutex<Option<SessionEndCallback>>,
    session_end_handled: AtomicBool,
    pending_hotkey: Mutex<Option<Option<String>>>,
    pending_balloon: Mutex<Option<(String, String)>>,
    hwnd: AtomicIsize,
    next_proxy_request: AtomicU64,
}

static ACTIVE_RUNTIME: OnceLock<Arc<TrayRuntime>> = OnceLock::new();
static TASKBAR_CREATED_MSG: AtomicU64 = AtomicU64::new(0);

struct IconSet {
    size: u32,
    normal: HICON,
    system_proxy: HICON,
    tun: HICON,
    owned: Vec<HICON>,
}

impl IconSet {
    fn load(size: u32) -> Self {
        let fallback = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
        let mut owned = Vec::with_capacity(3);
        let mut render = |indicator| {
            super::tray_windows_icon::render_windows_tray_icon(indicator, size)
                .and_then(|rgba| rgba_image_to_hicon(&rgba))
                .inspect(|&hicon| owned.push(hicon))
        };
        let normal = render(TrayIndicator::None).unwrap_or(fallback);
        let system_proxy = render(TrayIndicator::SystemProxy).unwrap_or(normal);
        let tun = render(TrayIndicator::Tun).unwrap_or(normal);
        Self {
            size,
            normal,
            system_proxy,
            tun,
            owned,
        }
    }

    fn for_indicator(&self, indicator: TrayIndicator) -> HICON {
        match indicator {
            TrayIndicator::None => self.normal,
            TrayIndicator::SystemProxy => self.system_proxy,
            TrayIndicator::Tun => self.tun,
        }
    }
}

impl Drop for IconSet {
    fn drop(&mut self) {
        unsafe {
            for hicon in self.owned.drain(..) {
                if !hicon.is_null() {
                    DestroyIcon(hicon);
                }
            }
        }
    }
}

thread_local! {
    static TRAY_ICONS: std::cell::RefCell<Option<IconSet>> = const { std::cell::RefCell::new(None) };
    static HOTKEY_REG: std::cell::RefCell<Option<super::HotkeyRegistration<super::GlobalHotKeyBackend>>> =
        const { std::cell::RefCell::new(None) };
}

pub struct TrayService {
    runtime: Arc<TrayRuntime>,
}

impl TrayService {
    pub fn new() -> Result<Self, AppError> {
        let runtime = Arc::new(TrayRuntime {
            snapshot: Mutex::new(TraySnapshot::default()),
            callback: Mutex::new(None),
            session_end: Mutex::new(None),
            session_end_handled: AtomicBool::new(false),
            pending_hotkey: Mutex::new(None),
            pending_balloon: Mutex::new(None),
            hwnd: AtomicIsize::new(0),
            next_proxy_request: AtomicU64::new(1),
        });
        let _ = ACTIVE_RUNTIME.set(Arc::clone(&runtime));
        Ok(Self { runtime })
    }

    pub fn bind(self, on_command: impl Fn(TrayCommand) + Send + Sync + 'static) -> Arc<Self> {
        *self.runtime.callback.lock().unwrap() = Some(Arc::new(on_command));
        Arc::new(self)
    }

    /// Register a synchronous handler invoked on `WM_ENDSESSION(TRUE)` during
    /// Windows logoff/reboot so system proxy settings are restored as early as possible.
    pub fn set_session_end_handler(&self, on_session_end: impl Fn() + Send + Sync + 'static) {
        *self.runtime.session_end.lock().unwrap() = Some(Arc::new(on_session_end));
    }

    pub fn write_clipboard_text(text: &str) -> Result<(), AppError> {
        let owner = ACTIVE_RUNTIME
            .get()
            .map(|rt| rt.hwnd.load(Ordering::SeqCst) as HWND)
            .unwrap_or(std::ptr::null_mut());
        if owner.is_null() {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                "Windows clipboard write requires an active tray window handle",
            ));
        }
        let wide: Vec<u16> = OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let bytes = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            if OpenClipboard(owner) == 0 {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("OpenClipboard failed: {}", std::io::Error::last_os_error()),
                ));
            }
            if EmptyClipboard() == 0 {
                CloseClipboard();
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("EmptyClipboard failed: {}", std::io::Error::last_os_error()),
                ));
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if hmem.is_null() {
                CloseClipboard();
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "GlobalAlloc failed for clipboard",
                ));
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                GlobalFree(hmem);
                CloseClipboard();
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "GlobalLock failed for clipboard",
                ));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes);
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                let err = std::io::Error::last_os_error();
                GlobalFree(hmem);
                CloseClipboard();
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("SetClipboardData failed: {err}"),
                ));
            }
            CloseClipboard();
        }
        Ok(())
    }

    /// Run the daemon's Win32 message loop for the system tray and global hotkeys
    /// until `shutdown` signals exit.
    pub fn run_event_loop(
        self: &Arc<Self>,
        hotkey_sync: Receiver<Option<String>>,
        shutdown: Receiver<()>,
    ) {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Notify the daemon as early as possible during Windows logoff/reboot
            // so system proxy restoration runs while WinINet and HKCU are still live.
            let _ = SetProcessShutdownParameters(DAEMON_SHUTDOWN_LEVEL, 0);
        }

        let class_name = wide_null("VergeTrayWindowClass");
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        unsafe {
            let _ = RegisterClassW(&raw const wc);
            let taskbar_msg = RegisterWindowMessageW(wide_null("TaskbarCreated").as_ptr());
            TASKBAR_CREATED_MSG.store(u64::from(taskbar_msg), Ordering::SeqCst);
        }

        let title = wide_null(crate::identity::AppChannel::current().name());
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinstance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            eprintln!(
                "[verge] failed to create Windows tray window: {}",
                unsafe { GetLastError() }
            );
            let _ = shutdown.recv();
            return;
        }

        self.runtime.hwnd.store(hwnd as isize, Ordering::SeqCst);
        let icon_size = query_tray_icon_size(hwnd, None);
        TRAY_ICONS.with(|cell| {
            *cell.borrow_mut() = Some(IconSet::load(icon_size));
        });
        match super::GlobalHotKeyBackend::new() {
            Ok(backend) => {
                HOTKEY_REG.with(|cell| {
                    *cell.borrow_mut() = Some(super::HotkeyRegistration::new(backend));
                });
            }
            Err(error) => {
                eprintln!("[verge] global hotkey unavailable on Windows: {}", error.message);
            }
        }

        add_or_update_tray_icon(hwnd, &self.runtime.snapshot.lock().unwrap(), NIM_ADD);

        // Forward hotkey sync requests onto the Win32 GUI thread.
        let runtime_hk = Arc::clone(&self.runtime);
        std::thread::spawn(move || {
            while let Ok(desired) = hotkey_sync.recv() {
                *runtime_hk.pending_hotkey.lock().unwrap() = Some(desired);
                let target = runtime_hk.hwnd.load(Ordering::SeqCst);
                if target != 0 {
                    unsafe {
                        let _ = PostMessageW(target as HWND, WM_APP_SYNC_HOTKEY, 0, 0);
                    }
                }
            }
        });

        // Forward shutdown signal onto the Win32 GUI thread.
        let runtime_sd = Arc::clone(&self.runtime);
        std::thread::spawn(move || {
            let _ = shutdown.recv();
            let target = runtime_sd.hwnd.load(Ordering::SeqCst);
            if target != 0 {
                unsafe {
                    let _ = PostMessageW(target as HWND, WM_CLOSE, 0, 0);
                }
            }
        });

        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&raw const msg);
                DispatchMessageW(&raw const msg);
            }
        }

        self.runtime.hwnd.store(0, Ordering::SeqCst);
        HOTKEY_REG.with(|cell| {
            cell.borrow_mut().take();
        });
        TRAY_ICONS.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}

pub(crate) fn show_windows_tray_balloon(title: &str, body: &str) -> bool {
    let Some(runtime) = ACTIVE_RUNTIME.get() else {
        return false;
    };
    let target = runtime.hwnd.load(Ordering::SeqCst);
    if target == 0 {
        return false;
    }
    *runtime.pending_balloon.lock().unwrap() = Some((title.to_owned(), body.to_owned()));
    unsafe { PostMessageW(target as HWND, WM_APP_BALLOON, 0, 0) != 0 }
}

/// Fallback Windows desktop notification for processes without the daemon tray
/// HWND (such as the unfocused GUI process): creates and destroys its hidden
/// message-only `HWND` on the same dedicated thread (required by Win32
/// `DestroyWindow`) and returns synchronously once `NIM_ADD` succeeds or fails.
pub(crate) fn show_windows_standalone_balloon(title: &str, body: &str) -> bool {
    let title = title.to_owned();
    let body = body.to_owned();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("verge-win-notify".into())
        .spawn(move || {
            let class = wide_null("STATIC");
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            if hwnd.is_null() {
                let _ = tx.send(false);
                return;
            }
            let id = 0x5652_4745u32 ^ std::process::id();
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = id;
            nid.uFlags = NIF_INFO | NIF_STATE;
            nid.dwState = NIS_HIDDEN;
            nid.dwStateMask = NIS_HIDDEN;
            nid.dwInfoFlags = NIIF_INFO;
            write_wide_fixed(&mut nid.szInfoTitle, &title);
            write_wide_fixed(&mut nid.szInfo, &body);

            let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
            let _ = tx.send(added);
            if added {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let mut del: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
                del.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                del.hWnd = hwnd;
                del.uID = id;
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &del);
                }
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        });
    if spawned.is_err() {
        return false;
    }
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(false)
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
        *self.tray.runtime.snapshot.lock().unwrap() = snapshot;
        let target = self.tray.runtime.hwnd.load(Ordering::SeqCst);
        if target != 0 {
            unsafe {
                let _ = PostMessageW(target as HWND, WM_APP_UPDATE_TRAY, 0, 0);
            }
        }
    }

    pub fn begin_shutdown(&self) {
        let target = self.tray.runtime.hwnd.load(Ordering::SeqCst);
        if target != 0 {
            unsafe {
                let _ = PostMessageW(target as HWND, WM_CLOSE, 0, 0);
            }
        }
    }
}

fn wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn write_wide_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
    dst.fill(0);
    for (slot, ch) in dst.iter_mut().take(N - 1).zip(text.encode_utf16()) {
        *slot = ch;
    }
}

fn add_or_update_tray_icon(hwnd: HWND, snapshot: &TraySnapshot, message: u32) {
    let icon = TRAY_ICONS.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|set| set.for_indicator(snapshot.indicator))
            .unwrap_or(std::ptr::null_mut())
    });
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = icon;
    let tip = match snapshot.indicator {
        TrayIndicator::Tun => format!("{} — TUN", crate::identity::AppChannel::current().name()),
        TrayIndicator::SystemProxy => {
            format!("{} — System Proxy", crate::identity::AppChannel::current().name())
        }
        TrayIndicator::None => crate::identity::AppChannel::current().name().to_owned(),
    };
    write_wide_fixed(&mut nid.szTip, &tip);
    unsafe {
        let _ = Shell_NotifyIconW(message, &raw const nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &raw const nid);
    }
}

fn show_balloon_on_hwnd(hwnd: HWND, title: &str, body: &str) {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    write_wide_fixed(&mut nid.szInfoTitle, title);
    write_wide_fixed(&mut nid.szInfo, body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const nid);
    }
}

fn emit_command(cmd: TrayCommand) {
    if let Some(runtime) = ACTIVE_RUNTIME.get()
        && let Some(cb) = runtime.callback.lock().unwrap().as_ref().cloned()
    {
        cb(cmd);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::SeqCst) as u32;
    if taskbar_created != 0 && msg == taskbar_created {
        reload_tray_icons_if_needed(hwnd, None);
        if let Some(runtime) = ACTIVE_RUNTIME.get() {
            add_or_update_tray_icon(hwnd, &runtime.snapshot.lock().unwrap(), NIM_ADD);
        }
        return 0;
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let event = (lparam & 0xffff) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    emit_command(TrayCommand::ShowMainWindow);
                }
                WM_RBUTTONUP => {
                    show_context_menu(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_APP_UPDATE_TRAY => {
            if let Some(runtime) = ACTIVE_RUNTIME.get() {
                let snapshot = runtime.snapshot.lock().unwrap().clone();
                add_or_update_tray_icon(hwnd, &snapshot, NIM_MODIFY);
            }
            0
        }
        WM_APP_SYNC_HOTKEY => {
            if let Some(runtime) = ACTIVE_RUNTIME.get()
                && let Some(desired) = runtime.pending_hotkey.lock().unwrap().take()
            {
                let result = HOTKEY_REG.with(|cell| {
                    cell.borrow_mut()
                        .as_mut()
                        .map(|reg| reg.sync(desired.as_deref()))
                });
                if let Some(Err(error)) = result {
                    eprintln!("[verge] [error] global hotkey sync failed: {}", error.message);
                    show_balloon_on_hwnd(
                        hwnd,
                        crate::identity::AppChannel::current().name(),
                        &error.message,
                    );
                }
            }
            0
        }
        WM_APP_BALLOON => {
            if let Some(runtime) = ACTIVE_RUNTIME.get()
                && let Some((title, body)) = runtime.pending_balloon.lock().unwrap().take()
            {
                show_balloon_on_hwnd(hwnd, &title, &body);
            }
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xffff) as u32;
            if reload_tray_icons_if_needed(hwnd, (new_dpi > 0).then_some(new_dpi))
                && let Some(runtime) = ACTIVE_RUNTIME.get()
            {
                let snapshot = runtime.snapshot.lock().unwrap().clone();
                add_or_update_tray_icon(hwnd, &snapshot, NIM_MODIFY);
            }
            0
        }
        WM_SETTINGCHANGE => {
            if reload_tray_icons_if_needed(hwnd, None)
                && let Some(runtime) = ACTIVE_RUNTIME.get()
            {
                let snapshot = runtime.snapshot.lock().unwrap().clone();
                add_or_update_tray_icon(hwnd, &snapshot, NIM_MODIFY);
            }
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                if let Some(runtime) = ACTIVE_RUNTIME.get()
                    && !runtime.session_end_handled.swap(true, Ordering::SeqCst)
                {
                    let handler = runtime.session_end.lock().unwrap().clone();
                    if let Some(handler) = handler {
                        handler();
                    }
                }
                remove_tray_icon(hwnd);
            }
            0
        }
        WM_CLOSE => {
            remove_tray_icon(hwnd);
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn show_context_menu(hwnd: HWND) {
    let Some(runtime) = ACTIVE_RUNTIME.get() else {
        return;
    };
    let snapshot = runtime.snapshot.lock().unwrap().clone();
    let menu_state = &snapshot.menu;
    let lang = Lang::from_code(&menu_state.language);

    let mut actions: Vec<TrayCommand> = Vec::new();
    let mut push_cmd = |cmd: TrayCommand| -> usize {
        actions.push(cmd);
        actions.len()
    };

    unsafe {
        let root: HMENU = CreatePopupMenu();
        if root.is_null() {
            return;
        }
        let append_item = |menu: HMENU, label: &str, id: usize, checked: bool, enabled: bool| {
            let mut flags = MF_STRING;
            if checked {
                flags |= MF_CHECKED;
            }
            if !enabled {
                flags |= MF_GRAYED;
            }
            let wide = wide_null(label);
            let _ = AppendMenuW(menu, flags, id, wide.as_ptr());
        };
        let append_sep = |menu: HMENU| {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        };

        // Show main window
        let show_id = push_cmd(TrayCommand::ShowMainWindow);
        append_item(root, tr(lang, "tray.show"), show_id, false, true);
        append_sep(root);

        // System proxy toggle
        let next_req = runtime.next_proxy_request.fetch_add(1, Ordering::Relaxed);
        let sp_id = push_cmd(TrayCommand::SetSystemProxy {
            enabled: !menu_state.system_proxy_enabled,
            request_id: next_req,
        });
        append_item(
            root,
            tr(lang, "tray.system_proxy"),
            sp_id,
            menu_state.system_proxy_enabled,
            menu_state.system_proxy_enabled || menu_state.can_enable_system_proxy,
        );

        // Copy proxy env
        let copy_id = push_cmd(TrayCommand::CopyProxyEnv);
        append_item(
            root,
            tr(lang, "tray.copy_env"),
            copy_id,
            false,
            menu_state.proxy_env_command.is_some(),
        );
        append_sep(root);

        // Mode submenu
        let mode_menu = CreatePopupMenu();
        for (mode, key) in [
            (RunMode::Rule, "tray.mode.rule"),
            (RunMode::Global, "tray.mode.global"),
            (RunMode::Direct, "tray.mode.direct"),
        ] {
            let id = push_cmd(TrayCommand::SetMode(mode));
            append_item(
                mode_menu,
                tr(lang, key),
                id,
                menu_state.mode == Some(mode),
                menu_state.mode.is_some(),
            );
        }
        let _ = AppendMenuW(
            root,
            MF_POPUP,
            mode_menu as usize,
            wide_null(tr(lang, "tray.outbound_mode")).as_ptr(),
        );

        // Profiles submenu
        if !menu_state.profiles.is_empty() {
            let prof_menu = CreatePopupMenu();
            for (pid, name) in &menu_state.profiles {
                let id = push_cmd(TrayCommand::SelectProfile(pid.clone()));
                append_item(
                    prof_menu,
                    name,
                    id,
                    menu_state.selected_profile.as_ref() == Some(pid),
                    true,
                );
            }
            if menu_state.can_update_profile {
                append_sep(prof_menu);
                let upd_id = push_cmd(TrayCommand::UpdateCurrentProfile);
                append_item(prof_menu, tr(lang, "tray.update_profile"), upd_id, false, true);
            }
            let _ = AppendMenuW(
                root,
                MF_POPUP,
                prof_menu as usize,
                wide_null(tr(lang, "tray.profiles")).as_ptr(),
            );
        }

        // Proxy groups submenu (matches macOS tray mode filtering & selectable group kinds)
        match menu_state.mode {
            Some(RunMode::Global) => {
                if let Some(global) = menu_state.groups.iter().find(|g| g.name == "GLOBAL") {
                    let groups_menu = CreatePopupMenu();
                    let selectable = matches!(
                        global.kind.as_str(),
                        "Selector" | "URLTest" | "Fallback"
                    );
                    for member in &global.members {
                        let id = push_cmd(TrayCommand::SelectProxy {
                            group: global.name.clone(),
                            proxy: member.clone(),
                        });
                        append_item(
                            groups_menu,
                            member,
                            id,
                            global.selected.as_deref() == Some(member.as_str()),
                            selectable,
                        );
                    }
                    let _ = AppendMenuW(
                        root,
                        MF_POPUP,
                        groups_menu as usize,
                        wide_null(tr(lang, "tray.proxies")).as_ptr(),
                    );
                }
            }
            Some(RunMode::Rule) => {
                let rule_groups: Vec<&ProxyGroup> = menu_state
                    .groups
                    .iter()
                    .filter(|g| g.name != "GLOBAL")
                    .collect();
                if !rule_groups.is_empty() {
                    let groups_menu = CreatePopupMenu();
                    for group in rule_groups {
                        let sub = CreatePopupMenu();
                        let selectable = matches!(
                            group.kind.as_str(),
                            "Selector" | "URLTest" | "Fallback"
                        );
                        for member in &group.members {
                            let id = push_cmd(TrayCommand::SelectProxy {
                                group: group.name.clone(),
                                proxy: member.clone(),
                            });
                            append_item(
                                sub,
                                member,
                                id,
                                group.selected.as_deref() == Some(member.as_str()),
                                selectable,
                            );
                        }
                        let title = group.selected.as_ref().map_or_else(
                            || group.name.clone(),
                            |selected| format!("{} · {selected}", group.name),
                        );
                        let _ = AppendMenuW(
                            groups_menu,
                            MF_POPUP,
                            sub as usize,
                            wide_null(&title).as_ptr(),
                        );
                    }
                    let _ = AppendMenuW(
                        root,
                        MF_POPUP,
                        groups_menu as usize,
                        wide_null(tr(lang, "tray.proxies")).as_ptr(),
                    );
                }
            }
            _ => {}
        }

        // MitM submenu
        let mitm_menu = CreatePopupMenu();
        if menu_state.mitm_running {
            let stop_id = push_cmd(TrayCommand::StopMitm);
            append_item(mitm_menu, tr(lang, "tray.mitm.stop"), stop_id, false, true);
            let pause_id = push_cmd(TrayCommand::SetMitmPaused {
                paused: !menu_state.mitm_paused,
            });
            append_item(
                mitm_menu,
                if menu_state.mitm_paused {
                    tr(lang, "tray.mitm.resume")
                } else {
                    tr(lang, "tray.mitm.pause")
                },
                pause_id,
                menu_state.mitm_paused,
                true,
            );
        } else {
            let start_id = push_cmd(TrayCommand::StartMitm);
            append_item(
                mitm_menu,
                tr(lang, "tray.mitm.start"),
                start_id,
                false,
                menu_state.can_start_mitm,
            );
        }
        let open_mitm_id = push_cmd(TrayCommand::OpenMitmPage);
        append_item(mitm_menu, tr(lang, "tray.mitm.open"), open_mitm_id, false, true);
        let _ = AppendMenuW(
            root,
            MF_POPUP,
            mitm_menu as usize,
            wide_null(tr(lang, "tray.mitm")).as_ptr(),
        );

        // Open directories submenu
        let dir_menu = CreatePopupMenu();
        for (dir, key) in [
            (TrayDirectory::Data, "tray.directory.data"),
            (TrayDirectory::Profiles, "tray.directory.profiles"),
            (TrayDirectory::Logs, "tray.directory.logs"),
        ] {
            let id = push_cmd(TrayCommand::OpenDirectory(dir));
            append_item(dir_menu, tr(lang, key), id, false, true);
        }
        let _ = AppendMenuW(
            root,
            MF_POPUP,
            dir_menu as usize,
            wide_null(tr(lang, "tray.open_directory")).as_ptr(),
        );

        append_sep(root);
        let restart_core_id = push_cmd(TrayCommand::RestartCore);
        append_item(root, tr(lang, "tray.restart_core"), restart_core_id, false, true);
        if menu_state.can_restart_application {
            let restart_app_id = push_cmd(TrayCommand::RestartApplication);
            append_item(root, tr(lang, "tray.restart_app"), restart_app_id, false, true);
        }
        append_sep(root);
        let quit_id = push_cmd(TrayCommand::Quit);
        append_item(root, tr(lang, "tray.quit"), quit_id, false, true);

        let mut pt = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&raw mut pt);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            root,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as usize;
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        let _ = DestroyMenu(root);

        if selected > 0
            && let Some(cmd) = actions.into_iter().nth(selected - 1)
        {
            emit_command(cmd);
        }
    }
}

fn query_tray_icon_size(hwnd: HWND, dpi_override: Option<u32>) -> u32 {
    let dpi = dpi_override.unwrap_or_else(|| unsafe { GetDpiForWindow(hwnd) });
    let metric = if dpi > 0 {
        let cx = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) };
        let cy = unsafe { GetSystemMetricsForDpi(SM_CYSMICON, dpi) };
        cx.max(cy)
    } else {
        let cx = unsafe { GetSystemMetrics(SM_CXSMICON) };
        let cy = unsafe { GetSystemMetrics(SM_CYSMICON) };
        cx.max(cy)
    };
    super::tray_windows_icon::normalize_icon_size(metric)
}

fn reload_tray_icons_if_needed(hwnd: HWND, dpi_override: Option<u32>) -> bool {
    let desired_size = query_tray_icon_size(hwnd, dpi_override);
    TRAY_ICONS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_some_and(|set| set.size == desired_size) {
            return false;
        }
        *slot = Some(IconSet::load(desired_size));
        true
    })
}

fn rgba_image_to_hicon(rgba: &image::RgbaImage) -> Option<HICON> {
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }

    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width as i32;
    // Top-down DIB
    bmi.bmiHeader.biHeight = -(height as i32);
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let color_bmp = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &raw const bmi,
            DIB_RGB_COLORS,
            &raw mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if color_bmp.is_null() || bits.is_null() {
        return None;
    }

    let dst = unsafe {
        std::slice::from_raw_parts_mut(bits.cast::<u8>(), (width * height * 4) as usize)
    };
    let (src_pixels, _) = rgba.as_raw().as_chunks::<4>();
    let (dst_pixels, _) = dst.as_chunks_mut::<4>();
    for (&[r, g, b, a], pixel) in src_pixels.iter().zip(dst_pixels) {
        *pixel = [b, g, r, a];
    }

    // Zero-initialized 1bpp monochrome AND mask (WORD-aligned scanlines) so
    // CreateIconIndirect relies deterministically on the 32-bit alpha channel.
    let mask_stride = ((width as usize).div_ceil(16)) * 2;
    let mask_bits = vec![0u8; mask_stride * height as usize];
    let mask_bmp = unsafe {
        CreateBitmap(
            width as i32,
            height as i32,
            1,
            1,
            mask_bits.as_ptr().cast(),
        )
    };
    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let hicon = unsafe { CreateIconIndirect(&raw const icon_info) };
    unsafe {
        if !mask_bmp.is_null() {
            DeleteObject(mask_bmp);
        }
        DeleteObject(color_bmp);
    }
    (!hicon.is_null()).then_some(hicon)
}
