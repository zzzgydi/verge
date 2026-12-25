use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read},
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::types::{TapCaptureConfig, TapLogEntry, TapReadyMessage},
};

#[cfg(windows)]
pub const TAPD_BINARY_NAME: &str = "verge-tapd.exe";
#[cfg(not(windows))]
pub const TAPD_BINARY_NAME: &str = "verge-tapd";

const READY_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_STDERR_BYTES: usize = 16 * 1024;
const MAX_TAP_LOG_LINES: usize = 1000;
const MAX_TAP_PENDING_LINE_BYTES: usize = 8 * 1024;

pub fn tap_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tap")
}

pub fn resolve_tapd_binary(
    env_override: Option<PathBuf>,
    data_dir: &Path,
    bundled_resources: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = env_override
        && path.is_file()
    {
        return Some(path);
    }

    let managed = data_dir.join("bin").join(TAPD_BINARY_NAME);
    if managed.is_file() {
        return Some(managed);
    }

    if let Some(resources) = bundled_resources {
        for candidate in [
            resources.join("bin").join(TAPD_BINARY_NAME),
            resources.join("sidecar").join(TAPD_BINARY_NAME),
            resources.join(TAPD_BINARY_NAME),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(TAPD_BINARY_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if cfg!(debug_assertions) {
        let mut roots = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
        {
            roots.push(parent.to_path_buf());
        }
        if let Some(candidate) = resolve_dev_sibling_tapd(&roots) {
            return Some(candidate);
        }
    }

    None
}

pub(crate) fn resolve_dev_sibling_tapd(roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        for ancestor in root.ancestors().take(6) {
            let candidate = ancestor
                .join("verge-tap")
                .join("bin")
                .join(TAPD_BINARY_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn allocate_loopback_port() -> Result<u16, AppError> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to allocate loopback port: {error}"),
        )
    })?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to read allocated loopback port: {error}"),
            )
        })
}

pub struct TapdProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    ready: TapReadyMessage,
    proxy_port: u16,
    return_port: u16,
    stderr_tail: Arc<Mutex<VecDeque<u8>>>,
    logs: Arc<Mutex<VecDeque<TapLogEntry>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl TapdProcess {
    pub fn spawn(
        binary: &Path,
        data_dir: &Path,
        return_port: u16,
        config: &TapCaptureConfig,
    ) -> Result<Self, AppError> {
        config.validate()?;
        let normalized = config.normalized();

        if !binary.is_file() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format!("verge-tapd binary not found at {}", binary.display()),
            ));
        }
        if return_port == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "tap return_port must be non-zero",
            ));
        }

        fs::create_dir_all(data_dir).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to create tap data dir {}: {error}",
                    data_dir.display()
                ),
            )
        })?;

        let mut command = Command::new(binary);
        command
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--proxy-addr")
            .arg("127.0.0.1:0")
            .arg("--api-addr")
            .arg("127.0.0.1:0")
            .arg("--upstream")
            .arg(format!("http://127.0.0.1:{return_port}"))
            .arg("--ready-json")
            .arg("--exit-on-stdin-eof")
            .arg("--parent-pid")
            .arg(std::process::id().to_string())
            .arg("--no-runtime-file")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if !normalized.bypass_hosts.is_empty() {
            command
                .arg("--bypass")
                .arg(normalized.bypass_hosts.join(","));
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed to spawn {}: {error}", binary.display()),
            )
        })?;

        let Some(stdin) = child.stdin.take() else {
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stdin pipe unavailable",
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stdout pipe unavailable",
            ));
        };
        let Some(stderr) = child.stderr.take() else {
            drop(stdin);
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stderr pipe unavailable",
            ));
        };

        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(1024)));
        let stderr_buffer = Arc::clone(&stderr_tail);
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(256)));
        let logs_buffer = Arc::clone(&logs);
        let stderr_thread = thread::spawn(move || {
            drain_stderr(stderr, stderr_buffer, logs_buffer);
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let outcome = reader.read_line(&mut line).map(|bytes| (bytes, line));
            let _ = ready_tx.send(outcome);
        });

        let ready_line = match ready_rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok((bytes, line))) if bytes > 0 => line,
            Ok(Ok(_)) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        "verge-tapd exited before emitting ready handshake",
                        &detail,
                    ),
                ));
            }
            Ok(Err(error)) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        &format!("failed reading verge-tapd ready handshake: {error}"),
                        &detail,
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::RequestTimeout,
                    format_startup_error(
                        "timed out waiting for verge-tapd ready handshake",
                        &detail,
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        "verge-tapd ready handshake reader terminated unexpectedly",
                        &detail,
                    ),
                ));
            }
        };

        let ready: TapReadyMessage = match serde_json::from_str(ready_line.trim()) {
            Ok(parsed) => parsed,
            Err(error) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        &format!("invalid verge-tapd ready JSON: {error}"),
                        &detail,
                    ),
                ));
            }
        };

        if ready.r#type != "ready" {
            drop(stdin);
            kill_and_reap(&mut child);
            let _ = stderr_thread.join();
            let detail = read_stderr_tail(&stderr_tail);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format_startup_error(
                    &format!("unexpected verge-tapd handshake type {:?}", ready.r#type),
                    &detail,
                ),
            ));
        }

        let proxy_port = match parse_addr_port(&ready.proxy_addr) {
            Ok(port) => port,
            Err(error) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                return Err(error);
            }
        };

        Ok(Self {
            child,
            stdin: Some(stdin),
            ready,
            proxy_port,
            return_port,
            stderr_tail,
            logs,
            stderr_thread: Some(stderr_thread),
        })
    }

    pub fn ready(&self) -> &TapReadyMessage {
        &self.ready
    }

    pub fn proxy_port(&self) -> u16 {
        self.proxy_port
    }

    pub fn return_port(&self) -> u16 {
        self.return_port
    }

    pub fn stderr_tail(&self) -> String {
        read_stderr_tail(&self.stderr_tail)
    }

    pub fn logs(&self) -> Vec<TapLogEntry> {
        let Ok(guard) = self.logs.lock() else {
            return Vec::new();
        };
        guard.iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        if let Ok(mut guard) = self.logs.lock() {
            guard.clear();
        }
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        self.stdin.take();

        if matches!(self.child.try_wait(), Ok(Some(_))) {
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
            return;
        }

        #[cfg(unix)]
        {
            let pid = self.child.id();
            if let Ok(pid) = libc::pid_t::try_from(pid)
                && pid > 0
            {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGTERM);
                }
            }
        }

        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    if let Some(handle) = self.stderr_thread.take() {
                        let _ = handle.join();
                    }
                    return;
                }
                Ok(None) => thread::sleep(STOP_POLL_INTERVAL),
                Err(_) => break,
            }
        }

        kill_and_reap(&mut self.child);
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TapdProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn drain_stderr(
    mut reader: impl Read,
    buffer: Arc<Mutex<VecDeque<u8>>>,
    logs: Arc<Mutex<VecDeque<TapLogEntry>>>,
) {
    let mut chunk = [0u8; 1024];
    let mut pending_line = Vec::with_capacity(256);
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if let Ok(mut guard) = buffer.lock() {
                    let slice = if count >= MAX_STDERR_BYTES {
                        guard.clear();
                        &chunk[count - MAX_STDERR_BYTES..count]
                    } else {
                        let overflow = (guard.len() + count).saturating_sub(MAX_STDERR_BYTES);
                        for _ in 0..overflow {
                            guard.pop_front();
                        }
                        &chunk[..count]
                    };
                    guard.extend(slice.iter().copied());
                }
                for &byte in &chunk[..count] {
                    if byte == b'\n' {
                        flush_log_line(&mut pending_line, &logs);
                    } else {
                        pending_line.push(byte);
                        if pending_line.len() >= MAX_TAP_PENDING_LINE_BYTES {
                            flush_log_line(&mut pending_line, &logs);
                        }
                    }
                }
            }
        }
    }
    if !pending_line.is_empty() {
        flush_log_line(&mut pending_line, &logs);
    }
}

fn flush_log_line(pending_line: &mut Vec<u8>, logs: &Arc<Mutex<VecDeque<TapLogEntry>>>) {
    if pending_line.is_empty() {
        return;
    }
    let raw = String::from_utf8_lossy(pending_line);
    let trimmed = raw.trim_end_matches('\r').trim();
    if !trimmed.is_empty() {
        let entry = TapLogEntry {
            level: infer_tap_log_level(trimmed).to_owned(),
            payload: trimmed.to_owned(),
        };
        if let Ok(mut guard) = logs.lock() {
            while guard.len() >= MAX_TAP_LOG_LINES {
                guard.pop_front();
            }
            guard.push_back(entry);
        }
    }
    pending_line.clear();
}

pub(crate) fn infer_tap_log_level(line: &str) -> &'static str {
    let lower = line.to_ascii_lowercase();
    if lower.contains("level=error")
        || lower.contains("level=fatal")
        || lower.contains("\"level\":\"error\"")
        || lower.contains("\"level\":\"fatal\"")
        || lower.contains("[error]")
        || lower.contains("[err]")
        || lower.contains("[fatal]")
        || lower.starts_with("error:")
        || lower.starts_with("err:")
        || lower.starts_with("fatal:")
        || lower.starts_with("panic:")
        || lower.contains(" error ")
        || lower.contains(" fatal ")
        || lower.contains(" error: ")
    {
        "error"
    } else if lower.contains("level=warn")
        || lower.contains("\"level\":\"warn")
        || lower.contains("[warn]")
        || lower.contains("[warning]")
        || lower.starts_with("warn:")
        || lower.starts_with("warning:")
        || lower.contains(" warn ")
        || lower.contains(" warning ")
        || lower.contains(" warn: ")
        || lower.contains(" warning: ")
    {
        "warning"
    } else if lower.contains("level=debug")
        || lower.contains("level=trace")
        || lower.contains("\"level\":\"debug\"")
        || lower.contains("\"level\":\"trace\"")
        || lower.contains("[debug]")
        || lower.contains("[trace]")
        || lower.starts_with("debug:")
        || lower.contains(" debug ")
        || lower.contains(" debug: ")
    {
        "debug"
    } else {
        "info"
    }
}

fn read_stderr_tail(buffer: &Arc<Mutex<VecDeque<u8>>>) -> String {
    let Ok(guard) = buffer.lock() else {
        return String::new();
    };
    let bytes: Vec<u8> = guard.iter().copied().collect();
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

fn format_startup_error(summary: &str, stderr: &str) -> String {
    if stderr.is_empty() {
        summary.to_owned()
    } else {
        format!("{summary}: {stderr}")
    }
}

fn parse_addr_port(addr: &str) -> Result<u16, AppError> {
    let port = addr
        .parse::<SocketAddr>()
        .ok()
        .map(|socket| socket.port())
        .or_else(|| {
            addr.rsplit_once(':')
                .and_then(|(_, raw)| raw.parse::<u16>().ok())
        });
    match port {
        Some(port) if port != 0 => Ok(port),
        _ => Err(AppError::new(
            ErrorCode::CoreUnavailable,
            format!("invalid verge-tapd proxy_addr {addr:?}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn infer_tap_log_level_recognizes_common_formats_and_falls_back_to_info() {
        assert_eq!(
            infer_tap_log_level("time=2026-12-25 level=ERROR msg=\"dial failed\""),
            "error"
        );
        assert_eq!(
            infer_tap_log_level("2026/12/25 18:00:00 WARN upstream slow"),
            "warning"
        );
        assert_eq!(
            infer_tap_log_level("[DEBUG] tls handshake started"),
            "debug"
        );
        assert_eq!(
            infer_tap_log_level("2026/12/25 18:00:00 listening on 127.0.0.1:8888"),
            "info"
        );
        assert_eq!(
            infer_tap_log_level("GET https://example.com/debug?error=nil 200"),
            "info"
        );
    }

    #[test]
    fn drain_stderr_captures_bounded_log_ring_and_preserves_stderr_tail() {
        let mut input = String::new();
        for index in 0..(MAX_TAP_LOG_LINES + 25) {
            let level = match index % 4 {
                0 => "ERROR",
                1 => "WARN",
                2 => "DEBUG",
                _ => "INFO",
            };
            input.push_str(&format!("time=2026 level={level} msg=line-{index}\r\n"));
        }
        input.push_str("trailing partial line without newline");

        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        drain_stderr(
            Cursor::new(input.as_bytes()),
            Arc::clone(&tail),
            Arc::clone(&logs),
        );

        let entries: Vec<TapLogEntry> = logs.lock().unwrap().iter().cloned().collect();
        assert_eq!(entries.len(), MAX_TAP_LOG_LINES);
        assert_eq!(
            entries.first().unwrap().payload,
            "time=2026 level=DEBUG msg=line-26"
        );
        assert_eq!(entries.first().unwrap().level, "debug");
        assert_eq!(
            entries.last().unwrap().payload,
            "trailing partial line without newline"
        );
        assert_eq!(entries.last().unwrap().level, "info");
        assert!(read_stderr_tail(&tail).ends_with("trailing partial line without newline"));
    }
}
