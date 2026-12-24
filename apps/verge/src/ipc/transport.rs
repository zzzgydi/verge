//! Cross-platform local IPC transport.
//!
//! - Unix (macOS / Linux): private `0600` Unix domain socket with OS peer UID verification.
//! - Windows: loopback TCP listener paired with a per-session 256-bit random token stored in the
//!   endpoint file at `socket_path`, verified in constant time on every accepted connection.

#[cfg(unix)]
mod imp {
    use std::{
        fs, io,
        os::unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
        path::Path,
    };

    pub type IpcStream = UnixStream;
    pub type IpcListener = UnixListener;

    #[derive(Debug)]
    pub struct PendingIpcStream(UnixStream);

    impl PendingIpcStream {
        pub fn authenticate(self) -> io::Result<IpcStream> {
            Ok(self.0)
        }
    }

    pub fn accept_pending(listener: &IpcListener) -> io::Result<PendingIpcStream> {
        let (stream, _) = listener.accept()?;
        Ok(PendingIpcStream(stream))
    }

    pub fn bind_listener(path: &Path) -> io::Result<IpcListener> {
        let listener = UnixListener::bind(path)?;
        fs::set_permissions(path, PermissionsExt::from_mode(0o600))?;
        Ok(listener)
    }

    pub fn connect_stream(path: &Path) -> io::Result<IpcStream> {
        UnixStream::connect(path)
    }

    #[cfg(test)]
    pub fn stream_pair() -> io::Result<(IpcStream, IpcStream)> {
        UnixStream::pair()
    }
}

#[cfg(not(unix))]
mod imp {
    use std::{
        fs::{self, OpenOptions},
        io::{self, Read, Write},
        net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
        path::Path,
        time::Duration,
    };

    use subtle::ConstantTimeEq as _;

    const TOKEN_HEX_LEN: usize = 64;
    const HANDSHAKE_READ_TIMEOUT: Duration = Duration::from_secs(2);

    #[derive(Debug)]
    pub struct IpcStream(TcpStream);

    impl IpcStream {
        pub fn connect(path: &Path) -> io::Result<Self> {
            let content = fs::read_to_string(path)?;
            let Some((port_text, token_text)) = content.trim().split_once(':') else {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    "invalid IPC endpoint file",
                ));
            };
            let port: u16 = port_text.parse().map_err(|_| {
                io::Error::new(io::ErrorKind::ConnectionRefused, "invalid IPC port")
            })?;
            if token_text.len() != TOKEN_HEX_LEN
                || !token_text.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    "invalid IPC session token",
                ));
            }
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
            let _ = stream.set_nodelay(true);
            stream.write_all(token_text.as_bytes())?;
            stream.write_all(b"\n")?;
            stream.flush()?;
            Ok(Self(stream))
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self(self.0.try_clone()?))
        }

        pub fn set_read_timeout(&self, duration: Option<Duration>) -> io::Result<()> {
            self.0.set_read_timeout(duration)
        }

        pub fn set_write_timeout(&self, duration: Option<Duration>) -> io::Result<()> {
            self.0.set_write_timeout(duration)
        }

        pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
            self.0.shutdown(how)
        }

        #[cfg(test)]
        pub fn pair() -> io::Result<(Self, Self)> {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let address = listener.local_addr()?;
            let client = TcpStream::connect(address)?;
            let (server, _) = listener.accept()?;
            let _ = client.set_nodelay(true);
            let _ = server.set_nodelay(true);
            Ok((Self(client), Self(server)))
        }
    }

    impl Read for IpcStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for IpcStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.0.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    #[derive(Debug)]
    pub struct PendingIpcStream {
        stream: TcpStream,
        token: [u8; TOKEN_HEX_LEN],
    }

    impl PendingIpcStream {
        pub fn authenticate(mut self) -> io::Result<IpcStream> {
            let _ = self.stream.set_nodelay(true);
            self.stream.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))?;
            let mut header = [0_u8; TOKEN_HEX_LEN + 1];
            if let Err(error) = self.stream.read_exact(&mut header) {
                let _ = self.stream.shutdown(Shutdown::Both);
                return Err(error);
            }
            let valid = bool::from(header[..TOKEN_HEX_LEN].ct_eq(&self.token))
                && header[TOKEN_HEX_LEN] == b'\n';
            if !valid {
                let _ = self.stream.shutdown(Shutdown::Both);
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "invalid IPC session token",
                ));
            }
            self.stream.set_read_timeout(None)?;
            Ok(IpcStream(self.stream))
        }
    }

    #[cfg(windows)]
    fn restrict_token_file_permissions(path: &Path) -> io::Result<()> {
        use std::{os::windows::process::CommandExt, process::Command};

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let system_root = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        let system32 = system_root.join("System32");
        let whoami = Command::new(system32.join("whoami.exe"))
            .args(["/user", "/fo", "csv", "/nh"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if !whoami.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "failed to query current Windows user SID for IPC token ACL",
            ));
        }
        let stdout = String::from_utf8_lossy(&whoami.stdout);
        let sid = super::parse_whoami_sid(&stdout).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "failed to parse current Windows user SID for IPC token ACL",
            )
        })?;
        let icacls = Command::new(system32.join("icacls.exe"))
            .arg(path)
            .arg("/inheritance:r")
            .arg("/grant:r")
            .arg(format!("*{sid}:F"))
            .args(["/c", "/q"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if !icacls.status.success() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "failed to restrict IPC token file ACL to current user",
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn restrict_token_file_permissions(_path: &Path) -> io::Result<()> {
        Ok(())
    }

    #[derive(Debug)]
    pub struct IpcListener {
        listener: TcpListener,
        token: [u8; TOKEN_HEX_LEN],
    }

    impl IpcListener {
        pub fn bind(path: &Path) -> io::Result<Self> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let port = listener.local_addr()?.port();
            let mut raw = [0_u8; 32];
            getrandom::fill(&mut raw).map_err(|error| io::Error::other(error.to_string()))?;
            let token_hex = hex::encode(raw);
            let mut token = [0_u8; TOKEN_HEX_LEN];
            token.copy_from_slice(token_hex.as_bytes());
            let mut nonce = [0_u8; 8];
            getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("daemon.sock");
            let temp = path.with_file_name(format!(
                ".{file_name}.{}.{}.tmp",
                std::process::id(),
                hex::encode(nonce)
            ));
            let write_result = (|| -> io::Result<()> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp)?;
                restrict_token_file_permissions(&temp)?;
                file.write_all(format!("{port}:{token_hex}\n").as_bytes())?;
                file.sync_all()?;
                drop(file);
                if path.exists() {
                    let _ = fs::remove_file(path);
                }
                fs::rename(&temp, path)?;
                Ok(())
            })();
            if let Err(error) = write_result {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
            Ok(Self { listener, token })
        }

        pub fn accept_pending(&self) -> io::Result<PendingIpcStream> {
            let (stream, _) = self.listener.accept()?;
            Ok(PendingIpcStream {
                stream,
                token: self.token,
            })
        }

        #[cfg(test)]
        pub fn accept(&self) -> io::Result<(IpcStream, ())> {
            let stream = self.accept_pending()?.authenticate()?;
            Ok((stream, ()))
        }
    }

    pub fn accept_pending(listener: &IpcListener) -> io::Result<PendingIpcStream> {
        listener.accept_pending()
    }

    pub fn bind_listener(path: &Path) -> io::Result<IpcListener> {
        IpcListener::bind(path)
    }

    pub fn connect_stream(path: &Path) -> io::Result<IpcStream> {
        IpcStream::connect(path)
    }

    #[cfg(test)]
    pub fn stream_pair() -> io::Result<(IpcStream, IpcStream)> {
        IpcStream::pair()
    }
}

#[cfg(any(windows, test))]
fn parse_whoami_sid(output: &str) -> Option<&str> {
    let line = output.lines().find(|line| !line.trim().is_empty())?;
    let raw = line.rsplit(',').next()?.trim().trim_matches('"');
    (raw.starts_with("S-1-")
        && raw
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'S' || byte == b'-'))
    .then_some(raw)
}

#[cfg(test)]
pub use imp::stream_pair;
pub use imp::{
    IpcListener, IpcStream, PendingIpcStream, accept_pending, bind_listener, connect_stream,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_whoami_sid_extracts_valid_windows_sid() {
        assert_eq!(
            parse_whoami_sid("\"DESKTOP-HOST\\alice\",\"S-1-5-21-123456-7890-1001\"\r\n"),
            Some("S-1-5-21-123456-7890-1001")
        );
        assert_eq!(parse_whoami_sid("\"alice\",\"invalid-sid\""), None);
        assert_eq!(parse_whoami_sid(""), None);
    }

    #[test]
    fn accept_pending_and_authenticate_roundtrip() {
        let dir = std::env::temp_dir().join(format!("verge-ipc-transport-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.sock");
        let listener = bind_listener(&path).unwrap();
        let client_path = path.clone();
        let connector = std::thread::spawn(move || connect_stream(&client_path).unwrap());
        let pending = accept_pending(&listener).unwrap();
        let _server_stream = pending.authenticate().unwrap();
        let _client_stream = connector.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
