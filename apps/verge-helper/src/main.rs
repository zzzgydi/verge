#[cfg(unix)]
use std::{
    env,
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use verge_helper::{
    ConnectionLimiter, MAX_CONCURRENT_CONNECTIONS, MacTun, prepare_socket_path, restrict_socket,
    serve_connection, shared_tun_backend,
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
    let listener = UnixListener::bind(&socket)?;
    restrict_socket(&socket)?;
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(socket.as_os_str().as_bytes())?;
    // SAFETY: path is NUL-terminated; chown does not retain the pointer.
    if unsafe { libc::chown(path.as_ptr(), allowed_uid, u32::MAX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let tun = shared_tun_backend(MacTun::default());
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

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    verge_helper::windows_service::run_cli()
}

#[cfg(not(any(unix, windows)))]
fn main() {
    eprintln!("verge-helper is not supported on this platform");
    std::process::exit(1);
}
