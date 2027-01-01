#[cfg(unix)]
use super::*;
#[cfg(unix)]
use std::{os::fd::OwnedFd, time::Duration};

/// The socket owns the helper lease; drop closes it and releases helper routes.
#[cfg(unix)]
pub(crate) struct TunLease {
    stream: UnixStream,
    pub device: String,
    pub fd: OwnedFd,
    cleaned: bool,
    #[cfg(target_os = "macos")]
    supports_route_refresh: bool,
}
#[cfg(unix)]
impl TunLease {
    pub fn prepare(socket: &Path, ipv6: bool) -> Result<Self, AppError> {
        let capabilities = MacHelperClient::new(socket).capabilities()?;
        if capabilities.protocol_version != PROTOCOL_VERSION || !capabilities.tun_fd_lease {
            return Err(platform_error(
                "Install or repair the helper to use TUN descriptor leases",
            ));
        }
        let mut stream = UnixStream::connect(socket).map_err(platform_io_error)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .map_err(platform_io_error)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(platform_io_error)?;
        serde_json::to_writer(&mut stream, &HelperRequest::LeaseTun { ipv6 })
            .map_err(|_| platform_error("Cannot request TUN lease"))?;
        stream.write_all(b"\n").map_err(platform_io_error)?;
        let fd = verge_helper_protocol::descriptor::receive(&stream).map_err(platform_io_error)?;
        let response = read_response(&mut stream)?;
        match (response, fd) {
            (HelperResponse::TunEnabled { device }, Some(fd)) if valid_name(&device) => Ok(Self {
                stream,
                device,
                fd,
                cleaned: false,
                #[cfg(target_os = "macos")]
                supports_route_refresh: supports_route_refresh(
                    capabilities.helper_version.as_deref(),
                ),
            }),
            (HelperResponse::Error { code, message }, _) => Err(tun_helper_error(&code, &message)),
            _ => Err(platform_error("Invalid TUN lease response")),
        }
    }
    pub fn activate(&mut self) -> Result<(), AppError> {
        self.stream.write_all(b"R").map_err(platform_io_error)?;
        match read_response(&mut self.stream)? {
            HelperResponse::TunEnabled { device } if device == self.device => Ok(()),
            HelperResponse::Error { code, message } => {
                self.cleaned = matches!(
                    read_response(&mut self.stream),
                    Ok(HelperResponse::TunDisabled)
                );
                Err(tun_helper_error(&code, &message))
            }
            _ => Err(platform_error("Invalid TUN readiness response")),
        }
    }
    #[cfg(target_os = "macos")]
    pub(crate) fn network_changed(&mut self) -> Result<(), AppError> {
        // Earlier helpers release the lease on ANY byte after activation.
        if self.supports_route_refresh {
            self.stream.write_all(b"N").map_err(platform_io_error)?;
        }
        Ok(())
    }

    pub fn release(mut self) -> Result<(), AppError> {
        if self.cleaned {
            return Ok(());
        }
        // A retiring helper may have already sent its final cleanup result.
        let response_pending = matches!(self.peek(), Ok(1));
        drop(self.fd);
        if !response_pending {
            self.stream.write_all(b"Q").map_err(platform_io_error)?;
        }
        match read_response(&mut self.stream)? {
            HelperResponse::TunDisabled => Ok(()),
            HelperResponse::Error { code, message } => Err(helper_call_error(&code, &message)),
            _ => Err(platform_error("Invalid TUN cleanup response")),
        }
    }
    fn peek(&self) -> io::Result<usize> {
        use std::os::fd::AsRawFd;
        let mut byte = 0u8;
        // SAFETY: nonblocking peek reads at most one byte from this borrowed socket.
        let n = unsafe {
            libc::recv(
                self.stream.as_raw_fd(),
                (&raw mut byte).cast(),
                1,
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }

    pub fn connected(&self) -> bool {
        self.peek().is_err_and(|e| {
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            )
        })
    }

    /// Only EOF or reset proves the old service disappeared. A queued
    /// response may be a real cleanup failure and must not be discarded.
    pub(crate) fn peer_closed(&self) -> bool {
        match self.peek() {
            Ok(n) => n == 0,
            Err(error) => error.kind() == io::ErrorKind::ConnectionReset,
        }
    }
}
#[cfg(target_os = "macos")]
fn supports_route_refresh(version: Option<&str>) -> bool {
    version
        .and_then(|v| semver::Version::parse(v).ok())
        .is_some_and(|v| v >= semver::Version::new(0, 1, 2))
}

#[cfg(all(target_os = "macos", test))]
#[test]
fn legacy_helpers_never_receive_a_refresh_byte() {
    for version in [None, Some("unknown"), Some("0.1.1"), Some("0.1.2-beta.1")] {
        assert!(!supports_route_refresh(version));
    }
    assert!(supports_route_refresh(Some("0.1.2")));
}

#[cfg(unix)]
const TUN_ROUTE_CONFLICT_HELPER_CODE: &str = "tun_route_conflict";
const TUN_ROUTE_CONFLICT_PREFIX: &str = "TUN_ROUTE_CONFLICT:";

#[cfg(unix)]
fn tun_helper_error(code: &str, message: &str) -> AppError {
    if code == TUN_ROUTE_CONFLICT_HELPER_CODE {
        let detail = message
            .strip_prefix(TUN_ROUTE_CONFLICT_PREFIX)
            .unwrap_or(message);
        return AppError::new(
            ErrorCode::Conflict,
            format!("{TUN_ROUTE_CONFLICT_PREFIX}{detail}"),
        );
    }
    helper_call_error(code, message)
}

fn valid_name(name: &str) -> bool {
    name.strip_prefix("utun").is_some_and(|n| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok()
    })
}

fn valid_conflict_interface(name: &str) -> bool {
    if name.starts_with("utun") {
        return valid_name(name);
    }
    let bytes = name.as_bytes();
    (1..=15).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}
#[cfg(unix)]
fn read_response(stream: &mut UnixStream) -> Result<HelperResponse, AppError> {
    let mut response = String::new();
    BufReader::with_capacity(1, stream)
        .take(MAX_REQUEST_BYTES)
        .read_line(&mut response)
        .map_err(platform_io_error)?;
    serde_json::from_str(&response).map_err(|_| platform_error("Invalid helper response"))
}

#[cfg(not(unix))]
use super::{AppError, Path, platform_error};

#[cfg(windows)]
pub(crate) struct TunLease {
    pipe: Option<std::fs::File>,
    pub device: String,
    pub pid: u32,
}

#[cfg(windows)]
impl TunLease {
    /// Lightweight marker held by `Backend` while `CoreSupervisor` owns the
    /// active Windows helper pipe lease (so `self.tun_lease.is_some()` tracks
    /// TUN state uniformly across platforms without duplicating the pipe handle).
    pub fn managed_marker(device: impl Into<String>) -> Self {
        Self {
            pipe: None,
            device: device.into(),
            pid: 0,
        }
    }

    pub fn start_managed_core(
        pipe_path: &Path,
        binary: &Path,
        working_dir: &Path,
        config_path: &Path,
    ) -> Result<Self, AppError> {
        use super::{
            HelperRequest, HelperResponse, MacHelperClient, PROTOCOL_VERSION, helper_call_error,
            open_windows_helper_pipe, platform_io_error, read_windows_pipe_line,
        };
        use std::io::Write as _;

        let capabilities = MacHelperClient::new(pipe_path).capabilities()?;
        if capabilities.protocol_version != PROTOCOL_VERSION || !capabilities.managed_core_tun {
            return Err(platform_error(
                "Install or repair the Windows privileged helper to enable TUN mode",
            ));
        }
        let mut pipe = open_windows_helper_pipe(pipe_path, std::time::Duration::from_secs(5))
            .map_err(platform_io_error)?;
        let req = HelperRequest::StartCore {
            binary: binary.display().to_string(),
            working_dir: working_dir.display().to_string(),
            config_path: config_path.display().to_string(),
        };
        let mut payload = serde_json::to_vec(&req)
            .map_err(|_| platform_error("Cannot serialize StartCore request"))?;
        payload.push(b'\n');
        pipe.write_all(&payload).map_err(platform_io_error)?;

        let response = read_windows_pipe_line(&mut pipe, std::time::Duration::from_secs(10))
            .map_err(platform_io_error)?;
        match serde_json::from_str::<HelperResponse>(&response)
            .map_err(|_| platform_error("Invalid Windows helper StartCore response"))?
        {
            HelperResponse::CoreStarted { pid } => Ok(Self {
                pipe: Some(pipe),
                device: "Verge".into(),
                pid,
            }),
            HelperResponse::Error { code, message } => Err(helper_call_error(&code, &message)),
            _ => Err(platform_error(
                "Unexpected Windows helper StartCore response",
            )),
        }
    }

    pub fn release(mut self) -> Result<(), AppError> {
        use super::{HelperResponse, helper_call_error, platform_io_error, read_windows_pipe_line};
        use std::io::Write as _;

        let Some(mut pipe) = self.pipe.take() else {
            return Ok(());
        };
        pipe.write_all(b"Q").map_err(platform_io_error)?;
        let response = read_windows_pipe_line(&mut pipe, std::time::Duration::from_secs(5))
            .map_err(platform_io_error)?;
        drop(pipe);
        match serde_json::from_str::<HelperResponse>(&response)
            .map_err(|_| platform_error("Invalid Windows helper StopCore response"))?
        {
            HelperResponse::CoreStopped => Ok(()),
            HelperResponse::Error { code, message } => Err(helper_call_error(&code, &message)),
            _ => Err(platform_error(
                "Unexpected Windows helper StopCore response",
            )),
        }
    }

    pub fn connected(&self) -> bool {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;

        let Some(pipe) = &self.pipe else {
            // Marker lease delegates live connection checking to `CoreSupervisor`.
            return true;
        };
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle() as HANDLE,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        };
        // During an active lease the helper stays silent until the managed core exits
        // and emits `CoreStopped\n`; readable bytes mean the core has already stopped.
        ok != 0 && avail == 0
    }
}

#[cfg(all(not(unix), not(windows)))]
pub(crate) struct TunLease {
    pub device: String,
}

#[cfg(all(not(unix), not(windows)))]
impl TunLease {
    pub fn release(self) -> Result<(), AppError> {
        Ok(())
    }

    pub fn connected(&self) -> bool {
        false
    }
}

impl TunLease {
    /// Parses a dedicated helper route-conflict error (`ErrorCode::Conflict` + `TUN_ROUTE_CONFLICT:`
    /// prefix). Returns `None` for ordinary `Conflict` errors so unrelated flows stay unchanged.
    /// Returns `Some(Some(iface))` when a validated interface token is present, or `Some(None)` to
    /// fall back to generic route-conflict wording.
    pub(crate) fn parse_route_conflict_error(error: &super::AppError) -> Option<Option<&str>> {
        if error.code != super::ErrorCode::Conflict {
            return None;
        }
        let payload = error.message.strip_prefix(TUN_ROUTE_CONFLICT_PREFIX)?;
        let candidate = payload
            .split_once(':')
            .map_or(payload, |(iface, _)| iface)
            .trim();
        Some(valid_conflict_interface(candidate).then_some(candidate))
    }
}

#[cfg(test)]
mod conflict_parse_tests {
    use super::{TUN_ROUTE_CONFLICT_PREFIX, TunLease};
    use crate::domain::{AppError, ErrorCode};

    #[test]
    fn parses_only_dedicated_route_conflict_errors_and_validates_interface_tokens() {
        let with_utun = AppError::new(
            ErrorCode::Conflict,
            format!("{TUN_ROUTE_CONFLICT_PREFIX}utun4:0.0.0.0/1,128.0.0.0/1"),
        );
        assert_eq!(
            TunLease::parse_route_conflict_error(&with_utun),
            Some(Some("utun4"))
        );

        let with_en0 = AppError::new(
            ErrorCode::Conflict,
            format!("{TUN_ROUTE_CONFLICT_PREFIX}en0:0.0.0.0/1"),
        );
        assert_eq!(
            TunLease::parse_route_conflict_error(&with_en0),
            Some(Some("en0"))
        );

        for fallback_payload in [
            "0.0.0.0/1",
            "::/1",
            "utun:0.0.0.0/1",
            "utunX:0.0.0.0/1",
            "utun4 (extra):0.0.0.0/1",
            "",
        ] {
            let err = AppError::new(
                ErrorCode::Conflict,
                format!("{TUN_ROUTE_CONFLICT_PREFIX}{fallback_payload}"),
            );
            assert_eq!(
                TunLease::parse_route_conflict_error(&err),
                Some(None),
                "expected fallback for payload {fallback_payload:?}"
            );
        }

        // Wrong error code with matching prefix must NOT be classified as route conflict.
        let wrong_code = AppError::new(
            ErrorCode::PlatformFailed,
            format!("{TUN_ROUTE_CONFLICT_PREFIX}utun4:0.0.0.0/1"),
        );
        assert_eq!(TunLease::parse_route_conflict_error(&wrong_code), None);

        // Ordinary Conflict errors must remain untouched.
        for ordinary in [
            "Runtime changed",
            "Cancelled",
            "Save DNS and IPv6 settings before enabling TUN",
            "Disable TUN before changing DNS or IPv6",
            "helper: utun4",
        ] {
            let err = AppError::new(ErrorCode::Conflict, ordinary);
            assert_eq!(
                TunLease::parse_route_conflict_error(&err),
                None,
                "ordinary conflict {ordinary:?} must not match"
            );
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        os::{fd::AsFd, unix::net::UnixListener},
        sync::{Arc, Mutex},
    };
    pub(crate) struct FakeTun {
        pub calls: Arc<Mutex<Vec<String>>>,
        pub fd: OwnedFd,
    }
    impl verge_helper::TunBackend for FakeTun {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn descriptor(&self, _: &str) -> Result<OwnedFd, verge_helper::HelperFailure> {
            Ok(self.fd.as_fd().try_clone_to_owned().unwrap())
        }
        fn enable_tun(
            &mut self,
            _: &verge_helper::ValidatedTun,
        ) -> Result<String, verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("prepare".into());
            Ok("utun9".into())
        }
        fn activate(&mut self, _: &str, ipv6: bool) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push(format!("activate:{ipv6}"));
            Ok(())
        }
        #[cfg(target_os = "macos")]
        fn refresh_lease_routes(
            &mut self,
            _: u64,
            device: &str,
            ipv6: bool,
        ) -> Result<(), verge_helper::HelperFailure> {
            assert_eq!(device, "utun9");
            assert!(ipv6);
            self.calls.lock().unwrap().push("refresh".into());
            Ok(())
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("release".into());
            Ok(())
        }
    }
    #[test]
    fn release_reads_queued_cleanup_results_after_helper_exit() {
        for response in [
            HelperResponse::TunDisabled,
            HelperResponse::Error {
                code: "tun_cleanup_failed".into(),
                message: "cleanup failed".into(),
            },
        ] {
            let (stream, mut helper) = UnixStream::pair().unwrap();
            let lease = TunLease {
                stream,
                device: "utun9".into(),
                fd: std::fs::File::open("/dev/null").unwrap().into(),
                cleaned: false,
                #[cfg(target_os = "macos")]
                supports_route_refresh: true,
            };
            serde_json::to_writer(&mut helper, &response).unwrap();
            helper.write_all(b"\n").unwrap();
            drop(helper);
            assert!(!lease.peer_closed());
            let result = lease.release();
            if matches!(response, HelperResponse::TunDisabled) {
                result.unwrap();
            } else {
                assert_eq!(result.unwrap_err().message, "helper: cleanup failed");
            }
        }
    }

    #[test]
    fn client_negotiates_descriptor_lease_and_releases_on_drop_or_explicitly() {
        for explicit in [false, true] {
            let path = std::env::temp_dir()
                .join(format!("verge-tun-{}-{explicit}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).unwrap();
            let calls = Arc::new(Mutex::new(vec![]));
            let (source, _peer) = UnixStream::pair().unwrap();
            let backend = verge_helper::shared_tun_backend(FakeTun {
                calls: calls.clone(),
                fd: source.into(),
            });
            let worker = std::thread::spawn(move || {
                for _ in 0..2 {
                    let (stream, _) = listener.accept().unwrap();
                    verge_helper::serve_connection(stream, verge_helper::current_uid(), &backend)
                        .unwrap();
                }
            });
            let mut lease = TunLease::prepare(&path, true).unwrap();
            assert!(lease.connected());
            assert_eq!(*calls.lock().unwrap(), ["prepare"]);
            lease.activate().unwrap();
            assert!(lease.connected());
            #[cfg(target_os = "macos")]
            lease.network_changed().unwrap();
            if explicit {
                lease.release().unwrap();
            } else {
                drop(lease);
            }
            worker.join().unwrap();
            #[cfg(target_os = "macos")]
            let expected = ["prepare", "activate:true", "refresh", "release"];
            #[cfg(not(target_os = "macos"))]
            let expected = ["prepare", "activate:true", "release"];
            assert_eq!(*calls.lock().unwrap(), expected);
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn old_helper_is_rejected_before_requesting_a_device() {
        let path = std::env::temp_dir().join(format!("verge-tun-old-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&stream).read_line(&mut request).unwrap();
            stream
                .write_all(
                    b"{\"type\":\"capabilities\",\"protocol_version\":1,\"tun_lifecycle\":true}\n",
                )
                .unwrap();
        });
        assert!(
            TunLease::prepare(&path, false)
                .err()
                .unwrap()
                .message
                .contains("repair")
        );
        worker.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn activate_maps_tun_route_conflict_and_marks_lease_cleaned() {
        struct ConflictTun {
            calls: Arc<Mutex<Vec<String>>>,
            fd: OwnedFd,
        }
        impl verge_helper::TunBackend for ConflictTun {
            fn tun_lifecycle_supported(&self) -> bool {
                true
            }
            fn tun_fd_lease_supported(&self) -> bool {
                true
            }
            fn descriptor(&self, _: &str) -> Result<OwnedFd, verge_helper::HelperFailure> {
                Ok(self.fd.as_fd().try_clone_to_owned().unwrap())
            }
            fn enable_tun(
                &mut self,
                _: &verge_helper::ValidatedTun,
            ) -> Result<String, verge_helper::HelperFailure> {
                self.calls.lock().unwrap().push("prepare".into());
                Ok("utun9".into())
            }
            fn activate(&mut self, _: &str, _: bool) -> Result<(), verge_helper::HelperFailure> {
                self.calls.lock().unwrap().push("activate".into());
                Err(verge_helper::HelperFailure {
                    code: TUN_ROUTE_CONFLICT_HELPER_CODE,
                    message: format!("{TUN_ROUTE_CONFLICT_PREFIX}utun4:0.0.0.0/1"),
                })
            }
            fn disable_tun(&mut self, _: Option<&str>) -> Result<(), verge_helper::HelperFailure> {
                self.calls.lock().unwrap().push("release".into());
                Ok(())
            }
        }

        let path =
            std::env::temp_dir().join(format!("verge-tun-conflict-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (source, _peer) = UnixStream::pair().unwrap();
        let backend = verge_helper::shared_tun_backend(ConflictTun {
            calls: calls.clone(),
            fd: source.into(),
        });
        let worker = std::thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                verge_helper::serve_connection(stream, verge_helper::current_uid(), &backend)
                    .unwrap();
            }
        });
        let mut lease = TunLease::prepare(&path, false).unwrap();
        let error = lease.activate().unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(
            TunLease::parse_route_conflict_error(&error),
            Some(Some("utun4"))
        );
        lease.release().unwrap();
        worker.join().unwrap();
        assert_eq!(*calls.lock().unwrap(), ["prepare", "activate", "release"]);
        std::fs::remove_file(path).unwrap();
    }
}
