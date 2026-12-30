//! 双进程守护相关的平台辅助：socket 路径、守护进程拉起、无窗口 AppKit 事件循环。

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[cfg(unix)]
pub use super::rotating_log::StderrLog;

#[cfg(not(unix))]
pub struct StderrLog {
    #[cfg(windows)]
    _file: Option<std::fs::File>,
}

#[cfg(not(unix))]
impl StderrLog {
    pub fn flush(&self, _timeout: std::time::Duration) -> io::Result<()> {
        #[cfg(windows)]
        if let Some(mut file) = self._file.as_ref() {
            use std::io::Write as _;
            file.flush()?;
        }
        Ok(())
    }
}

/// 守护进程 IPC 端点的固定路径（`runtime/daemon.sock`，用户私有）。
pub fn daemon_socket_path(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).daemon_socket()
}

/// 把当前进程的 stderr 重定向到 `{data_dir}/runtime/logs/verge.log`。
///
/// 守护进程与 GUI 进程都调用（双击启动时没有终端，日志必须落盘才能排查）。
/// stderr 经有界本机 socket 交给日志线程；跨进程锁协调轮转，保留当前文件与 3 份历史，
/// 每份最多 2 MiB。正常退出前用返回的 handle 有界等待写完；强制退出仍可能丢失末尾日志。
pub fn redirect_stderr_to_log(data_dir: &Path) -> io::Result<StderrLog> {
    let path = crate::config::DataPaths::new(data_dir)
        .logs_dir()
        .join("verge.log");
    redirect_stderr(&path)
}

/// 把 stderr 重定向到指定文件。
pub fn redirect_stderr(path: &Path) -> io::Result<StderrLog> {
    #[cfg(unix)]
    {
        super::rotating_log::redirect(path)
    }
    #[cfg(windows)]
    {
        redirect_stderr_windows(path)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "stderr redirection is not supported on this platform",
        ))
    }
}

#[cfg(windows)]
fn redirect_stderr_windows(path: &Path) -> io::Result<StderrLog> {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};

    const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
    const BACKUPS: usize = 3;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() >= MAX_LOG_BYTES) {
        for index in (1..=BACKUPS).rev() {
            let dst = path.with_extension(format!("log.{index}"));
            let src = if index == 1 {
                path.to_path_buf()
            } else {
                path.with_extension(format!("log.{}", index - 1))
            };
            if src.exists() {
                let _ = std::fs::remove_file(&dst);
                let _ = std::fs::rename(&src, &dst);
            }
        }
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let ok = unsafe { SetStdHandle(STD_ERROR_HANDLE, file.as_raw_handle() as _) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(StderrLog { _file: Some(file) })
}

/// 拉起守护进程：以 `--daemon` 参数重新执行当前可执行文件，并使其
/// 完全脱离当前进程（新进程组、stdio 重定向），保证 GUI
/// 进程退出或被杀时守护进程不受信号波及。
pub fn spawn_daemon_child() -> io::Result<std::process::Child> {
    let executable = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Command::new(executable)
            .arg("--daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    }
    #[cfg(not(unix))]
    {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            Command::new(executable)
                .arg("--daemon")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
                .spawn()
        }
        #[cfg(not(windows))]
        {
            let _ = executable;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "daemon spawning is not supported on this platform",
            ))
        }
    }
}

pub fn spawn_daemon() -> io::Result<()> {
    spawn_daemon_child().map(|_| ())
}

/// 在主线程运行无窗口 AppKit 事件循环，激活策略设为 `.accessory`
/// （只有菜单栏图标，无 Dock 图标）。阻塞直到进程退出。
///
/// 守护进程没有窗口，不加载 GPUI；这个循环只负责喂 NSStatusItem 与菜单事件。
#[cfg(target_os = "macos")]
pub fn run_accessory_appkit_loop() {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_foundation::MainThreadMarker;

    let marker = MainThreadMarker::new().expect("daemon main must run on the main thread");
    let app = NSApplication::sharedApplication(marker);
    // spawn 出来的守护进程不走 LaunchServices，Info.plist 的 LSUIElement 管不到它，
    // 激活策略必须在代码里设置。
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.run();
}

/// 非 macOS 平台暂无托盘型守护，占位（进程会在 main 分叉处报错退出）。
#[cfg(not(target_os = "macos"))]
pub fn run_accessory_appkit_loop() {
    eprintln!("Verge daemon mode is only supported on macOS");
    std::process::exit(1);
}

/// Restore hidden/minimized GUI windows before GPUI activates the application.
/// Called only by the GUI process on the AppKit main thread.
pub fn restore_gui_windows() {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{
            NSApplication, NSApplicationActivationPolicy as Policy,
            NSWindowCollectionBehavior as Behavior, NSWindowStyleMask,
        };
        let marker = MainThreadMarker::new().expect("GUI activation requires the main thread");
        let app = NSApplication::sharedApplication(marker);
        for window in app.windows() {
            // A hidden or minimized main window can report canBecomeMainWindow = NO.
            let style = window.styleMask();
            if !style.contains(NSWindowStyleMask::Titled | NSWindowStyleMask::Miniaturizable)
                || style.contains(NSWindowStyleMask::FullScreen)
            {
                continue;
            }

            // GPUI creates a normal resizable main window. Allow native dragging
            // into a Split View pair as well as moving to the foreground Space.
            let behavior = Behavior::MoveToActiveSpace
                | Behavior::CanJoinAllApplications
                | Behavior::FullScreenAllowsTiling;
            // AppKit checks the app policy when placing the window in another
            // app's full-screen Space. Restore the Dock identity before activation.
            let move_to_space = !window.isOnActiveSpace();
            let policy = app.activationPolicy();
            let switched = move_to_space
                && policy == Policy::Regular
                && app.setActivationPolicy(Policy::Accessory);
            window.setCollectionBehavior(if move_to_space {
                behavior | Behavior::FullScreenAuxiliary
            } else {
                behavior
            });
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            if move_to_space {
                window.makeKeyAndOrderFront(None);
            }
            if switched && !app.setActivationPolicy(policy) {
                eprintln!("[verge] failed to restore GUI activation policy");
            }
        }
        // Activating before placement switches back to the window's previous Space.
        app.unhideWithoutActivation();
    }
}

/// Removing FullScreenAuxiliary before the window becomes key can send it back
/// to the previous Space. Keeping it would disable the green full-screen button.
#[cfg(target_os = "macos")]
pub fn finish_gui_window_activation() {
    use objc2_app_kit::{NSApplication, NSWindowCollectionBehavior as Behavior};
    let marker = objc2::MainThreadMarker::new().expect("GUI activation requires the main thread");
    if let Some(window) = NSApplication::sharedApplication(marker).keyWindow() {
        let behavior = window.collectionBehavior();
        if window.canBecomeMainWindow() && behavior.contains(Behavior::FullScreenAuxiliary) {
            window.setCollectionBehavior(behavior - Behavior::FullScreenAuxiliary);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_socket_path_is_inside_data_dir() {
        let base = std::env::temp_dir().join("verge-data");
        let path = daemon_socket_path(&base);
        assert_eq!(path, base.join("runtime").join("daemon.sock"));
    }
}
