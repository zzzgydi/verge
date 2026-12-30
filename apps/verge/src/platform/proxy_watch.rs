//! Lightweight normal-user Windows & Linux system-proxy recovery watcher.
//!
//! Spawned only while the daemon actively owns the desktop system proxy.
//! The daemon keeps the watcher's `stdin` pipe open and sends JSON-line
//! `arm` / `disarm` commands as ownership changes:
//! - On normal proxy disable or clean daemon shutdown: daemon restores proxy,
//!   sends `disarm`, closes `stdin`, and reaps the watcher (zero residue).
//! - On abnormal daemon termination: the OS closes the daemon's write end of
//!   `stdin`, waking the watcher immediately with EOF so it restores the
//!   original proxy settings *only* if the recovery record still belongs to
//!   that daemon instance and live OS proxy still matches its applied target.
//! - On Windows logoff/reboot: the daemon runs at shutdown priority `0x03FF`
//!   and restores synchronously in `WM_ENDSESSION`; the watcher runs at
//!   priority `0x0100` with its own hidden top-level window as a fallback.
//! - On Linux logout/reboot/`SIGTERM`/`SIGINT`/`SIGHUP`: both daemon and
//!   watcher catch termination signals via an async-signal-safe self-pipe and
//!   serialize recovery through the single-writer recovery lock file.

use std::io;
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::io::BufRead;
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::sync::Mutex;

#[cfg(any(target_os = "windows", target_os = "linux", test))]
use serde::{Deserialize, Serialize};

#[cfg(any(target_os = "windows", target_os = "linux", test))]
use crate::domain::{AppError, SystemProxyTarget};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use crate::platform::desktop_proxy::{
    DesktopProxyBackend, DesktopSystemProxy, OwnedRecoveryOutcome,
};

#[cfg(any(target_os = "windows", target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ProxyWatchCommand {
    Arm { target: SystemProxyTarget },
    Disarm,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
#[derive(Debug, Default)]
pub(crate) struct ProxyWatchState {
    target: Option<SystemProxyTarget>,
    disarmed: bool,
    restored: bool,
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn apply_watch_line(state: &mut ProxyWatchState, line: &str) -> io::Result<bool> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let command: ProxyWatchCommand = serde_json::from_str(trimmed)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    match command {
        ProxyWatchCommand::Arm { target } => {
            if !state.disarmed {
                state.target = Some(target);
            }
            Ok(false)
        }
        ProxyWatchCommand::Disarm => {
            state.disarmed = true;
            state.target = None;
            Ok(true)
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub(crate) fn recover_once<B: DesktopProxyBackend>(
    state: &Mutex<ProxyWatchState>,
    proxy: &mut DesktopSystemProxy<B>,
    owner_id: &str,
) -> Result<Option<OwnedRecoveryOutcome>, AppError> {
    let mut guard = state.lock().expect("proxy watch state mutex poisoned");
    if guard.disarmed || guard.restored {
        return Ok(None);
    }
    let Some(target) = guard.target.clone() else {
        return Ok(None);
    };
    let outcome = proxy.recover_pending_if_owned(Some(owner_id), Some(&target))?;
    guard.restored = true;
    Ok(Some(outcome))
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
#[allow(dead_code)]
pub(crate) fn run_watch_stream<R: BufRead, B: DesktopProxyBackend>(
    mut reader: R,
    state: &Mutex<ProxyWatchState>,
    proxy: &mut DesktopSystemProxy<B>,
    owner_id: &str,
) -> Result<Option<OwnedRecoveryOutcome>, AppError> {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => {
                return recover_once(state, proxy, owner_id);
            }
            Ok(_) => match apply_watch_line(
                &mut state.lock().expect("proxy watch state mutex poisoned"),
                &line,
            ) {
                Ok(true) => return Ok(None),
                Ok(false) => {}
                Err(error) => {
                    eprintln!("[verge] ignoring malformed proxy-watch message: {error}");
                }
            },
            Err(_) => {
                return recover_once(state, proxy, owner_id);
            }
        }
    }
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn run_unix_watch_loop<B: DesktopProxyBackend>(
    stdin_fd: libc::c_int,
    signal_fd: libc::c_int,
    state: &Mutex<ProxyWatchState>,
    proxy: &mut DesktopSystemProxy<B>,
    owner_id: &str,
) -> Result<Option<OwnedRecoveryOutcome>, AppError> {
    const MAX_PENDING_LINE_BYTES: usize = 256 * 1024;
    let mut pending = Vec::<u8>::new();
    let mut buf = [0u8; 4096];
    loop {
        let mut fds = [
            libc::pollfd {
                fd: stdin_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: signal_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return recover_once(state, proxy, owner_id);
        }

        let stdin_revents = fds[0].revents;
        let signal_revents = fds[1].revents;

        if (stdin_revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
            let n = unsafe { libc::read(stdin_fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                let n = n as usize;
                pending.extend_from_slice(&buf[..n]);
                while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                    let raw_line: Vec<u8> = pending.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&raw_line);
                    match apply_watch_line(
                        &mut state.lock().expect("proxy watch state mutex poisoned"),
                        &line,
                    ) {
                        Ok(true) => return Ok(None),
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("[verge] ignoring malformed proxy-watch message: {error}");
                        }
                    }
                }
                if pending.len() > MAX_PENDING_LINE_BYTES {
                    pending.clear();
                }
                if n == buf.len() {
                    continue;
                }
            } else if n == 0 {
                if !pending.is_empty() {
                    let line = String::from_utf8_lossy(&pending);
                    if matches!(
                        apply_watch_line(
                            &mut state.lock().expect("proxy watch state mutex poisoned"),
                            &line,
                        ),
                        Ok(true)
                    ) {
                        return Ok(None);
                    }
                    pending.clear();
                }
                return recover_once(state, proxy, owner_id);
            } else {
                let err = io::Error::last_os_error();
                if err.kind() != io::ErrorKind::Interrupted
                    && err.kind() != io::ErrorKind::WouldBlock
                {
                    return recover_once(state, proxy, owner_id);
                }
            }
        }

        if (signal_revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            let _ = unsafe { libc::read(signal_fd, buf.as_mut_ptr().cast(), buf.len()) };
            return recover_once(state, proxy, owner_id);
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(crate) fn proxy_watch_main() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "proxy recovery watcher is only supported on Windows and Linux",
    ))
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod controller_impl {
    use super::*;
    use crate::platform::desktop_proxy::{NativeDesktopProxyBackend, process_proxy_owner_id};
    use std::{
        io::Write,
        path::PathBuf,
        process::{Child, ChildStdin, Command, Stdio},
        time::{Duration, Instant},
    };

    const DISARM_EXIT_TIMEOUT: Duration = Duration::from_secs(1);

    struct ProxyWatchChild {
        child: Child,
        stdin: Option<ChildStdin>,
    }

    impl ProxyWatchChild {
        fn spawn(
            executable: &PathBuf,
            recovery_path: &PathBuf,
            owner_id: &str,
        ) -> io::Result<Self> {
            let mut command = Command::new(executable);
            command
                .arg("--proxy-watch")
                .arg(recovery_path)
                .arg(owner_id)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt as _;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::process::CommandExt as _;
                // Isolate the watcher in its own process group so a signal targeting
                // the daemon's process group does not prevent crash recovery.
                command.process_group(0);
            }
            let mut child = command.spawn()?;
            let stdin = child.stdin.take();
            Ok(Self { child, stdin })
        }

        fn is_alive(&mut self) -> bool {
            matches!(self.child.try_wait(), Ok(None))
        }

        fn send(&mut self, command: &ProxyWatchCommand) -> io::Result<()> {
            let Some(stdin) = self.stdin.as_mut() else {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "proxy watcher stdin already closed",
                ));
            };
            let mut line = serde_json::to_vec(command).map_err(io::Error::other)?;
            line.push(b'\n');
            stdin.write_all(&line)?;
            stdin.flush()
        }

        fn disarm(mut self) {
            let _ = self.send(&ProxyWatchCommand::Disarm);
            // Close stdin immediately so the watcher unblocks and exits promptly.
            drop(self.stdin.take());
            let deadline = Instant::now() + DISARM_EXIT_TIMEOUT;
            while Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) | Err(_) => return,
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[derive(Default)]
    struct ControllerInner {
        armed_target: Option<SystemProxyTarget>,
        watcher: Option<ProxyWatchChild>,
        session_ending: bool,
    }

    /// Daemon-side coordinator for the lightweight desktop proxy recovery process
    /// and early session-end restore during Windows logoff/reboot or Linux
    /// termination/logout signals.
    pub(crate) struct ProxyWatchController {
        recovery_path: PathBuf,
        owner_id: String,
        executable: PathBuf,
        inner: Mutex<ControllerInner>,
    }

    impl ProxyWatchController {
        pub(crate) fn new(recovery_path: PathBuf) -> Self {
            Self {
                recovery_path,
                owner_id: process_proxy_owner_id().to_owned(),
                executable: std::env::current_exe().unwrap_or_default(),
                inner: Mutex::new(ControllerInner::default()),
            }
        }

        pub(crate) fn sync_target(&self, target: Option<&SystemProxyTarget>) {
            let mut inner = self.inner.lock().expect("proxy watch controller poisoned");
            match target {
                Some(target) => {
                    if inner.session_ending {
                        return;
                    }
                    inner.armed_target = Some(target.clone());
                    let command = ProxyWatchCommand::Arm {
                        target: target.clone(),
                    };
                    if let Some(watcher) = inner.watcher.as_mut()
                        && watcher.is_alive()
                        && watcher.send(&command).is_ok()
                    {
                        return;
                    }
                    if let Some(mut stale) = inner.watcher.take() {
                        let _ = stale.child.try_wait();
                    }
                    if self.executable.as_os_str().is_empty() {
                        return;
                    }
                    match ProxyWatchChild::spawn(
                        &self.executable,
                        &self.recovery_path,
                        &self.owner_id,
                    ) {
                        Ok(mut child) => {
                            if let Err(error) = child.send(&command) {
                                eprintln!(
                                    "[verge] failed to arm proxy recovery watcher: {error}"
                                );
                                child.disarm();
                            } else {
                                inner.watcher = Some(child);
                            }
                        }
                        Err(error) => {
                            eprintln!(
                                "[verge] failed to spawn proxy recovery watcher: {error}"
                            );
                        }
                    }
                }
                None => {
                    inner.armed_target = None;
                    if let Some(watcher) = inner.watcher.take() {
                        watcher.disarm();
                    }
                }
            }
        }

        /// Synchronously restore the system proxy if still owned by this daemon
        /// instance when the OS signals session end or process termination.
        pub(crate) fn handle_session_end(&self) {
            let mut inner = self.inner.lock().expect("proxy watch controller poisoned");
            inner.session_ending = true;
            let target = inner.armed_target.take();
            let mut proxy =
                DesktopSystemProxy::new(NativeDesktopProxyBackend, &self.recovery_path)
                    .with_owner_id(self.owner_id.clone());
            match proxy.recover_pending_if_owned(Some(&self.owner_id), target.as_ref()) {
                Ok(_) => {
                    if let Some(watcher) = inner.watcher.take() {
                        watcher.disarm();
                    }
                }
                Err(error) => {
                    eprintln!(
                        "[verge] early session-end proxy restore failed: {}",
                        error.message
                    );
                }
            }
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use controller_impl::ProxyWatchController;

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;
    use crate::platform::desktop_proxy::NativeDesktopProxyBackend;
    use std::{
        os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd},
        path::PathBuf,
        sync::{
            OnceLock,
            atomic::{AtomicI32, Ordering},
        },
    };

    static SIGNAL_WRITE_FD: AtomicI32 = AtomicI32::new(-1);
    static SIGNAL_WRITE_OWNER: OnceLock<OwnedFd> = OnceLock::new();

    extern "C" fn handle_termination_signal(sig: libc::c_int) {
        let fd = SIGNAL_WRITE_FD.load(Ordering::Relaxed);
        if fd >= 0 {
            let byte = [sig as u8];
            // SAFETY: `libc::write` is async-signal-safe and `fd` is `O_NONBLOCK`.
            let _ = unsafe { libc::write(fd, byte.as_ptr().cast(), 1) };
        }
    }

    fn set_cloexec(fd: libc::c_int) -> io::Result<()> {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn set_nonblock(fd: libc::c_int) -> io::Result<()> {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn install_termination_signal_pipe() -> io::Result<OwnedFd> {
        let mut fds = [0 as libc::c_int; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write_fd = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        set_cloexec(read_fd.as_raw_fd())?;
        set_cloexec(write_fd.as_raw_fd())?;
        set_nonblock(write_fd.as_raw_fd())?;

        let raw_write = write_fd.as_raw_fd();
        if SIGNAL_WRITE_OWNER.set(write_fd).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "termination signal pipe already installed",
            ));
        }
        SIGNAL_WRITE_FD.store(raw_write, Ordering::Release);

        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handle_termination_signal as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        unsafe {
            libc::sigemptyset(&raw mut action.sa_mask);
            for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                if libc::sigaction(sig, &raw const action, std::ptr::null_mut()) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(read_fd)
    }

    /// Install an async-signal-safe termination signal handler (`SIGTERM`,
    /// `SIGINT`, `SIGHUP`) for the Linux daemon process and invoke `on_terminate`
    /// on a dedicated waiter thread when a signal arrives.
    pub(crate) fn spawn_linux_termination_watcher(
        on_terminate: impl Fn() + Send + 'static,
    ) -> io::Result<()> {
        let read_fd = install_termination_signal_pipe()?;
        std::thread::Builder::new()
            .name("verge-linux-signal".into())
            .spawn(move || {
                let mut buf = [0u8; 16];
                loop {
                    let n = unsafe {
                        libc::read(read_fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len())
                    };
                    if n > 0 {
                        on_terminate();
                        continue;
                    }
                    if n == 0 {
                        break;
                    }
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
            })?;
        Ok(())
    }

    pub(crate) fn proxy_watch_main() -> io::Result<()> {
        let mut args = std::env::args_os().skip(2);
        let recovery_path = args
            .next()
            .filter(|arg| !arg.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing recovery path"))?;
        let owner_id = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing owner id"))?;

        let signal_fd = install_termination_signal_pipe()?;
        let state = Mutex::new(ProxyWatchState::default());
        let mut proxy = DesktopSystemProxy::new(NativeDesktopProxyBackend, &recovery_path)
            .with_owner_id(owner_id.clone());
        if let Err(error) = run_unix_watch_loop(
            libc::STDIN_FILENO,
            signal_fd.as_raw_fd(),
            &state,
            &mut proxy,
            &owner_id,
        ) {
            eprintln!("[verge] proxy recovery watcher failed: {}", error.message);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux_impl::{proxy_watch_main, spawn_linux_termination_watcher};

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use crate::platform::desktop_proxy::NativeDesktopProxyBackend;
    use std::{
        ffi::OsStr,
        io::BufReader,
        os::windows::ffi::OsStrExt as _,
        path::PathBuf,
        sync::{
            Arc, OnceLock,
            atomic::{AtomicIsize, Ordering},
        },
    };
    use windows_sys::Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::SetProcessShutdownParameters},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
            PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, WM_CLOSE, WM_DESTROY,
            WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        },
    };

    const WATCHER_SHUTDOWN_LEVEL: u32 = 0x0100;

    struct WatchContext {
        recovery_path: PathBuf,
        owner_id: String,
        state: Mutex<ProxyWatchState>,
        hwnd: AtomicIsize,
    }

    static WATCH_CONTEXT: OnceLock<Arc<WatchContext>> = OnceLock::new();

    fn wide_null(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn recover_context(context: &WatchContext) {
        let mut proxy =
            DesktopSystemProxy::new(NativeDesktopProxyBackend, &context.recovery_path)
                .with_owner_id(context.owner_id.clone());
        if let Err(error) = recover_once(&context.state, &mut proxy, &context.owner_id) {
            eprintln!("[verge] proxy recovery watcher failed: {}", error.message);
        }
    }

    unsafe extern "system" fn watch_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if wparam != 0 {
                    if let Some(context) = WATCH_CONTEXT.get() {
                        recover_context(context);
                    }
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                0
            }
            WM_CLOSE => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub(crate) fn proxy_watch_main() -> io::Result<()> {
        let mut args = std::env::args_os().skip(2);
        let recovery_path = args
            .next()
            .filter(|arg| !arg.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing recovery path"))?;
        let owner_id = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing owner id"))?;

        unsafe {
            // Stay alive behind the daemon (0x03FF) during Windows logoff/reboot so
            // the daemon restores first and this watcher remains as a safety net.
            let _ = SetProcessShutdownParameters(WATCHER_SHUTDOWN_LEVEL, 0);
        }

        let context = Arc::new(WatchContext {
            recovery_path,
            owner_id,
            state: Mutex::new(ProxyWatchState::default()),
            hwnd: AtomicIsize::new(0),
        });
        let _ = WATCH_CONTEXT.set(Arc::clone(&context));

        let class_name = wide_null("VergeProxyWatchWindowClass");
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(std::ptr::null()) };
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(watch_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        let hwnd = unsafe {
            let _ = RegisterClassW(&raw const wc);
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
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
            // Headless / non-interactive fallback: watch stdin directly on this thread.
            let stdin = io::stdin();
            let mut proxy =
                DesktopSystemProxy::new(NativeDesktopProxyBackend, &context.recovery_path)
                    .with_owner_id(context.owner_id.clone());
            if let Err(error) = run_watch_stream(
                BufReader::new(stdin.lock()),
                &context.state,
                &mut proxy,
                &context.owner_id,
            ) {
                eprintln!("[verge] proxy recovery watcher failed: {}", error.message);
            }
            return Ok(());
        }

        context.hwnd.store(hwnd as isize, Ordering::SeqCst);
        let reader_ctx = Arc::clone(&context);
        let _reader = std::thread::Builder::new()
            .name("verge-proxy-watch-stdin".into())
            .spawn(move || {
                let stdin = io::stdin();
                let mut proxy = DesktopSystemProxy::new(
                    NativeDesktopProxyBackend,
                    &reader_ctx.recovery_path,
                )
                .with_owner_id(reader_ctx.owner_id.clone());
                if let Err(error) = run_watch_stream(
                    BufReader::new(stdin.lock()),
                    &reader_ctx.state,
                    &mut proxy,
                    &reader_ctx.owner_id,
                ) {
                    eprintln!("[verge] proxy recovery watcher failed: {}", error.message);
                }
                let target = reader_ctx.hwnd.load(Ordering::SeqCst);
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
        context.hwnd.store(0, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub(crate) use windows_impl::proxy_watch_main;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        AutoProxyState, ProxyEndpoint, ProxyProtocolState, SystemProxyServiceState,
    };
    use crate::platform::desktop_proxy::{DEFAULT_DESKTOP_SERVICE, DesktopServiceSnapshot};
    use std::io::Cursor;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "verge-proxy-watch-test-{label}-{}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct FakeBackend {
        snapshot: DesktopServiceSnapshot,
        writes: usize,
    }

    impl FakeBackend {
        fn new(snapshot: DesktopServiceSnapshot) -> Self {
            Self {
                snapshot,
                writes: 0,
            }
        }
    }

    impl DesktopProxyBackend for FakeBackend {
        fn read_service(
            &mut self,
            _service: &str,
            _linux_backend_hint: Option<&str>,
        ) -> Result<DesktopServiceSnapshot, AppError> {
            Ok(self.snapshot.clone())
        }

        fn write_service(&mut self, snapshot: &DesktopServiceSnapshot) -> Result<(), AppError> {
            self.writes += 1;
            self.snapshot = snapshot.clone();
            Ok(())
        }
    }

    fn snapshot_with_manual(host: &str, port: u16, enabled: bool, wpad: bool) -> DesktopServiceSnapshot {
        let protocol = ProxyProtocolState {
            enabled,
            endpoint: ProxyEndpoint {
                host: host.into(),
                port,
            },
        };
        DesktopServiceSnapshot {
            service: SystemProxyServiceState {
                service: DEFAULT_DESKTOP_SERVICE.into(),
                web: protocol.clone(),
                secure_web: protocol.clone(),
                socks: protocol,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec!["corp.local".into()],
            },
            auto_detect: Some(wpad),
            linux_backend: None,
            linux_snapshot: None,
        }
    }

    fn encode_commands(commands: &[ProxyWatchCommand]) -> Vec<u8> {
        let mut out = Vec::new();
        for cmd in commands {
            out.extend_from_slice(&serde_json::to_vec(cmd).unwrap());
            out.push(b'\n');
        }
        out
    }

    #[test]
    fn abnormal_eof_after_arm_restores_original_and_disarm_leaves_no_write() {
        let dir = TempDir::new("arm-eof-disarm");
        let recovery_path = dir.0.join("recovery.json");
        let original = snapshot_with_manual("10.0.0.1", 8080, true, true);
        let verge_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };

        // 1. Arm -> abnormal EOF restores original config and deletes recovery.json.
        let mut proxy = DesktopSystemProxy::new(FakeBackend::new(original.clone()), &recovery_path)
            .with_owner_id("daemon-a");
        let services = proxy.list_network_services().unwrap();
        proxy.configure(&services, &verge_target).unwrap();

        let state = Mutex::new(ProxyWatchState::default());
        let stream = encode_commands(&[ProxyWatchCommand::Arm {
            target: verge_target.clone(),
        }]);
        let outcome =
            run_watch_stream(Cursor::new(stream), &state, &mut proxy, "daemon-a").unwrap();
        assert!(matches!(outcome, Some(OwnedRecoveryOutcome::Restored(_))));
        assert!(!recovery_path.exists());
        assert_eq!(proxy.state(&services).unwrap().services[0], original.service);

        // 2. Arm -> Disarm -> EOF does nothing (normal shutdown / proxy disable).
        proxy.configure(&services, &verge_target).unwrap();
        let state = Mutex::new(ProxyWatchState::default());
        let stream = encode_commands(&[
            ProxyWatchCommand::Arm {
                target: verge_target.clone(),
            },
            ProxyWatchCommand::Disarm,
        ]);
        let outcome =
            run_watch_stream(Cursor::new(stream), &state, &mut proxy, "daemon-a").unwrap();
        assert_eq!(outcome, None);
        assert!(verge_target.matches(&proxy.state(&services).unwrap()));
        assert!(recovery_path.is_file());

        // 3. EOF without ever being armed does nothing.
        let state = Mutex::new(ProxyWatchState::default());
        let outcome = run_watch_stream(Cursor::new(Vec::<u8>::new()), &state, &mut proxy, "daemon-a")
            .unwrap();
        assert_eq!(outcome, None);
        assert!(verge_target.matches(&proxy.state(&services).unwrap()));
    }

    #[test]
    fn abnormal_eof_skips_restore_when_user_changed_proxy_or_new_daemon_took_over() {
        let dir = TempDir::new("user-modified-and-new-owner");
        let recovery_path = dir.0.join("recovery.json");
        let original = snapshot_with_manual("", 0, false, true);
        let verge_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        let pac_target = SystemProxyTarget::Pac {
            url: "http://127.0.0.1:45000/proxy.pac".into(),
        };

        // 1. Re-arming on mode switch (Manual -> PAC) then EOF restores original.
        let mut proxy = DesktopSystemProxy::new(FakeBackend::new(original.clone()), &recovery_path)
            .with_owner_id("daemon-1");
        let services = proxy.list_network_services().unwrap();
        proxy.configure(&services, &verge_target).unwrap();
        proxy.configure(&services, &pac_target).unwrap();
        let state = Mutex::new(ProxyWatchState::default());
        let stream = encode_commands(&[
            ProxyWatchCommand::Arm {
                target: verge_target.clone(),
            },
            ProxyWatchCommand::Arm {
                target: pac_target.clone(),
            },
        ]);
        let outcome =
            run_watch_stream(Cursor::new(stream), &state, &mut proxy, "daemon-1").unwrap();
        assert!(matches!(outcome, Some(OwnedRecoveryOutcome::Restored(_))));
        assert!(!recovery_path.exists());

        // 2. User replaces proxy with their own config before daemon crashes -> preserved!
        proxy.configure(&services, &verge_target).unwrap();
        let user_custom = snapshot_with_manual("10.20.30.40", 9999, true, false);
        let mut user_proxy =
            DesktopSystemProxy::new(FakeBackend::new(user_custom.clone()), &recovery_path)
                .with_owner_id("daemon-1");
        let state = Mutex::new(ProxyWatchState::default());
        let stream = encode_commands(&[ProxyWatchCommand::Arm {
            target: verge_target.clone(),
        }]);
        let outcome =
            run_watch_stream(Cursor::new(stream), &state, &mut user_proxy, "daemon-1").unwrap();
        assert!(matches!(
            outcome,
            Some(OwnedRecoveryOutcome::SkippedUserModified(_))
        ));
        assert!(!recovery_path.exists());
        assert_eq!(
            user_proxy.state(&services).unwrap().services[0],
            user_custom.service
        );

        // 3. New daemon instance ("daemon-2") takes over before old watcher runs -> untouched!
        let mut daemon2 =
            DesktopSystemProxy::new(FakeBackend::new(user_custom.clone()), &recovery_path)
                .with_owner_id("daemon-2");
        let daemon2_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7898).unwrap(),
            bypass: vec!["localhost".into()],
        };
        daemon2.configure(&services, &daemon2_target).unwrap();
        let state = Mutex::new(ProxyWatchState::default());
        let stream = encode_commands(&[ProxyWatchCommand::Arm {
            target: verge_target,
        }]);
        let outcome =
            run_watch_stream(Cursor::new(stream), &state, &mut daemon2, "daemon-1").unwrap();
        assert_eq!(
            outcome,
            Some(OwnedRecoveryOutcome::OwnedByAnotherInstance)
        );
        assert!(recovery_path.is_file());
        assert!(daemon2_target.matches(&daemon2.state(&services).unwrap()));
    }

    #[test]
    fn recover_once_is_idempotent_across_session_end_and_eof() {
        let dir = TempDir::new("idempotent");
        let recovery_path = dir.0.join("recovery.json");
        let original = snapshot_with_manual("", 0, false, false);
        let target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };
        let mut proxy = DesktopSystemProxy::new(FakeBackend::new(original), &recovery_path)
            .with_owner_id("daemon-x");
        let services = proxy.list_network_services().unwrap();
        proxy.configure(&services, &target).unwrap();

        let state = Mutex::new(ProxyWatchState {
            target: Some(target),
            disarmed: false,
            restored: false,
        });
        let first = recover_once(&state, &mut proxy, "daemon-x").unwrap();
        assert!(matches!(first, Some(OwnedRecoveryOutcome::Restored(_))));
        let second = recover_once(&state, &mut proxy, "daemon-x").unwrap();
        assert_eq!(second, None);
    }

    #[cfg(unix)]
    #[test]
    fn unix_poll_watch_loop_handles_eof_disarm_signal_and_user_override() {
        use std::io::Write as _;
        use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

        fn make_pipe() -> (OwnedFd, std::fs::File) {
            let mut fds = [0 as libc::c_int; 2];
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            let read_fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
            let write_file = unsafe { std::fs::File::from_raw_fd(fds[1]) };
            (read_fd, write_file)
        }

        let dir = TempDir::new("unix-poll-loop");
        let recovery_path = dir.0.join("runtime").join("system-proxy-recovery.json");
        let original = snapshot_with_manual("192.0.2.10", 8080, true, false);
        let verge_target = SystemProxyTarget::Manual {
            endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
            bypass: vec!["localhost".into()],
        };

        // 1. Fragmented Arm message + EOF restores original proxy.
        let mut proxy = DesktopSystemProxy::new(FakeBackend::new(original.clone()), &recovery_path)
            .with_owner_id("linux-daemon-1");
        let services = proxy.list_network_services().unwrap();
        proxy.configure(&services, &verge_target).unwrap();
        let (stdin_r, mut stdin_w) = make_pipe();
        let (sig_r, _sig_w) = make_pipe();
        let encoded = encode_commands(&[ProxyWatchCommand::Arm {
            target: verge_target.clone(),
        }]);
        let (head, tail) = encoded.split_at(encoded.len() / 2);
        let head = head.to_vec();
        let tail = tail.to_vec();
        let feeder = std::thread::spawn(move || {
            stdin_w.write_all(&head).unwrap();
            stdin_w.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(15));
            stdin_w.write_all(&tail).unwrap();
            stdin_w.flush().unwrap();
            // Drop write end to simulate daemon crash / SIGKILL.
        });
        let state = Mutex::new(ProxyWatchState::default());
        let outcome = run_unix_watch_loop(
            stdin_r.as_raw_fd(),
            sig_r.as_raw_fd(),
            &state,
            &mut proxy,
            "linux-daemon-1",
        )
        .unwrap();
        feeder.join().unwrap();
        assert!(matches!(outcome, Some(OwnedRecoveryOutcome::Restored(_))));
        assert!(!recovery_path.exists());
        assert_eq!(proxy.state(&services).unwrap().services[0], original.service);

        // 2. Signal wakeup (simulating logout SIGTERM/SIGHUP) while stdin is still open
        // immediately restores original proxy.
        proxy.configure(&services, &verge_target).unwrap();
        let (stdin_r, mut stdin_w) = make_pipe();
        let (sig_r, mut sig_w) = make_pipe();
        let arm_bytes = encode_commands(&[ProxyWatchCommand::Arm {
            target: verge_target.clone(),
        }]);
        let feeder = std::thread::spawn(move || {
            stdin_w.write_all(&arm_bytes).unwrap();
            stdin_w.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            sig_w.write_all(&[libc::SIGTERM as u8]).unwrap();
            sig_w.flush().unwrap();
            // Keep stdin_w alive until signal triggers recovery.
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(stdin_w);
        });
        let state = Mutex::new(ProxyWatchState::default());
        let outcome = run_unix_watch_loop(
            stdin_r.as_raw_fd(),
            sig_r.as_raw_fd(),
            &state,
            &mut proxy,
            "linux-daemon-1",
        )
        .unwrap();
        feeder.join().unwrap();
        assert!(matches!(outcome, Some(OwnedRecoveryOutcome::Restored(_))));
        assert!(!recovery_path.exists());

        // 3. Disarm + simultaneous signal byte prioritizes Disarm and performs zero writes.
        proxy.configure(&services, &verge_target).unwrap();
        let (stdin_r, mut stdin_w) = make_pipe();
        let (sig_r, mut sig_w) = make_pipe();
        let disarm_bytes = encode_commands(&[
            ProxyWatchCommand::Arm {
                target: verge_target.clone(),
            },
            ProxyWatchCommand::Disarm,
        ]);
        stdin_w.write_all(&disarm_bytes).unwrap();
        stdin_w.flush().unwrap();
        sig_w.write_all(&[libc::SIGTERM as u8]).unwrap();
        sig_w.flush().unwrap();
        let state = Mutex::new(ProxyWatchState::default());
        let outcome = run_unix_watch_loop(
            stdin_r.as_raw_fd(),
            sig_r.as_raw_fd(),
            &state,
            &mut proxy,
            "linux-daemon-1",
        )
        .unwrap();
        assert_eq!(outcome, None);
        assert!(verge_target.matches(&proxy.state(&services).unwrap()));

        // 4. Signal wakeup when user already changed proxy preserves user's new proxy.
        let user_new = snapshot_with_manual("192.0.2.50", 3128, true, false);
        let mut user_proxy =
            DesktopSystemProxy::new(FakeBackend::new(user_new.clone()), &recovery_path)
                .with_owner_id("linux-daemon-1");
        let (stdin_r, mut stdin_w) = make_pipe();
        let (sig_r, mut sig_w) = make_pipe();
        stdin_w
            .write_all(&encode_commands(&[ProxyWatchCommand::Arm {
                target: verge_target,
            }]))
            .unwrap();
        stdin_w.flush().unwrap();
        sig_w.write_all(&[libc::SIGHUP as u8]).unwrap();
        sig_w.flush().unwrap();
        let state = Mutex::new(ProxyWatchState::default());
        let outcome = run_unix_watch_loop(
            stdin_r.as_raw_fd(),
            sig_r.as_raw_fd(),
            &state,
            &mut user_proxy,
            "linux-daemon-1",
        )
        .unwrap();
        assert!(matches!(
            outcome,
            Some(OwnedRecoveryOutcome::SkippedUserModified(_))
        ));
        assert!(!recovery_path.exists());
        assert_eq!(
            user_proxy.state(&services).unwrap().services[0],
            user_new.service
        );
    }
}
