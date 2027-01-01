#[cfg(unix)]
use std::{
    env,
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use verge_helper::{
    ConnectionLimiter, MAX_CONCURRENT_CONNECTIONS, MacTun, SharedTunBackend, prepare_socket_path,
    restrict_socket, serve_connection,
};

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if matches!(args.as_slice(), [flag] if flag == "--version" || flag == "-V") {
        println!("verge-helper {}", verge_helper::HELPER_VERSION);
        return Ok(());
    }
    let mut arguments = args.into_iter();
    if arguments.next().as_deref() != Some("--socket") {
        return Err(
            "usage: verge-helper [--version | --socket /var/run/verge-helper.sock --uid UID]"
                .into(),
        );
    }
    let socket = PathBuf::from(arguments.next().ok_or("missing socket path")?);
    if arguments.next().as_deref() != Some("--uid") {
        return Err("missing --uid".into());
    }
    let allowed_uid = arguments.next().ok_or("missing uid")?.parse::<u32>()?;
    if arguments.next().is_some() {
        return Err("unexpected helper arguments".into());
    }
    if socket.as_path() != Path::new("/var/run/verge-helper.sock") {
        return Err("helper socket must be /var/run/verge-helper.sock".into());
    }
    prepare_socket_path(&socket)?;
    let tun = std::sync::Arc::new(std::sync::Mutex::new(MacTun::default()));
    #[cfg(target_os = "macos")]
    {
        let service = tun.clone();
        watch_termination(move || {
            // Hold the backend lock through exit so queued requests cannot
            // install new routes between cleanup and process termination.
            let mut backend = service.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(error) = backend.shutdown_routes() {
                eprintln!("helper: shutdown cleanup failed: {}", error.message);
                std::process::exit(1);
            }
            std::process::exit(0);
        })?;
        let mut backend = tun.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(error) = backend.recover_routes() {
            // Leave proxy operations available. TUN creation retries cleanup.
            eprintln!("helper: startup route cleanup failed: {}", error.message);
        }
    }
    let listener = UnixListener::bind(&socket)?;
    restrict_socket(&socket)?;
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(socket.as_os_str().as_bytes())?;
    // SAFETY: path is NUL-terminated; chown does not retain the pointer.
    if unsafe { libc::chown(path.as_ptr(), allowed_uid, u32::MAX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let tun: SharedTunBackend = tun;
    let limiter = ConnectionLimiter::new(MAX_CONCURRENT_CONNECTIONS);
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let Some(permit) = limiter.try_acquire() else {
                    eprintln!(
                        "helper connection limit reached ({MAX_CONCURRENT_CONNECTIONS}), rejecting peer"
                    );
                    drop(stream);
                    continue;
                };
                let tun = tun.clone();
                if let Err(error) = std::thread::Builder::new()
                    .name("verge-helper-conn".into())
                    .spawn(move || {
                        let _permit = permit;
                        let _ = serve_connection(stream, allowed_uid, &tun);
                    })
                {
                    eprintln!("helper failed to spawn connection thread: {error}");
                }
            }
            Err(error) => eprintln!("helper accept failed: {error}"),
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn watch_termination(cleanup: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    use std::{
        io::Read,
        os::{fd::AsRawFd, unix::net::UnixStream},
    };
    let (mut reader, writer) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let sender = writer.try_clone()?;
        // SAFETY: the callback owns its nonblocking fd for the life of the
        // registration. Only the signal-safe write runs in signal context.
        unsafe {
            signal_hook_registry::register(signal, move || {
                libc::write(sender.as_raw_fd(), b"Q".as_ptr().cast(), 1);
            })?;
        }
    }
    std::thread::Builder::new()
        .name("helper-shutdown".into())
        .spawn(move || {
            if let Err(error) = reader.read_exact(&mut [0]) {
                eprintln!("helper: termination channel failed: {error}");
            }
            cleanup();
        })?;
    Ok(())
}

#[cfg(all(target_os = "macos", test))]
#[test]
fn termination_runs_cleanup_outside_the_signal_handler() {
    const CHILD: &str = "VERGE_HELPER_TEST_SIGNAL";
    if let Ok(value) = std::env::var(CHILD) {
        watch_termination(|| std::process::exit(0)).unwrap();
        // SAFETY: raise only a registered signal in this isolated test child.
        unsafe {
            libc::raise(value.parse().unwrap());
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        panic!("termination did not run cleanup");
    }
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "termination_runs_cleanup_outside_the_signal_handler",
            ])
            .env(CHILD, signal.to_string())
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    verge_helper::windows_service::run_cli()
}

#[cfg(not(any(unix, windows)))]
fn main() {
    eprintln!("verge-helper is not supported on this platform");
    std::process::exit(1);
}
