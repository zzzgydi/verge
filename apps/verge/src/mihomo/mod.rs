#[cfg(unix)]
mod watchdog;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
#[cfg(unix)]
pub(crate) use watchdog::run as core_watch_main;
#[cfg(not(unix))]
pub(crate) fn core_watch_main() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "core watchdog is only supported on unix platforms",
    ))
}

use crate::domain::{AppError, ErrorCode};

mod controller;
mod endpoint;
pub use endpoint::ControllerEndpoint;
mod port_guard;
pub(crate) use port_guard::{check_proxy_port_available, check_startup_proxy_port};
pub mod probe;
mod realtime;
pub(crate) mod rule_readiness;
mod sidecar;
mod tailscale;
pub(crate) use tailscale::AuthMonitor;

pub use crate::domain::{
    ConnectionSnapshot, LogEvent, MemoryEvent, ProxyGroup, RealtimeEvent, RealtimeTopic, RunMode,
    TrafficEvent,
};
pub use controller::{
    ControllerRequest, ControllerResponse, ControllerTransport, MihomoClient,
    TcpControllerTransport,
};
pub use realtime::{RealtimeOptions, RealtimeSubscription};
pub use sidecar::{
    ArtifactInstall, SIDECAR_BINARY_NAME, SidecarManifest, SidecarTarget, bundled_sidecar_path,
    install_verified_artifact, managed_sidecar_path, resolve_bundled_manifest,
    resolve_sidecar_binary,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MihomoConfig {
    pub binary: PathBuf,
    pub working_dir: PathBuf,
    pub controller: SocketAddr,
    pub secret: String,
    pub max_restarts: u32,
    pub restart_backoff: Duration,
    pub stop_timeout: Duration,
    pub log_capacity: usize,
}

impl MihomoConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        if !self.binary.is_file() {
            return Err(core_error(format!(
                "Mihomo binary does not exist: {}",
                self.binary.display()
            )));
        }
        if !self.working_dir.is_dir() {
            return Err(core_error(format!(
                "Mihomo working directory does not exist: {}",
                self.working_dir.display()
            )));
        }
        if !self.controller.ip().is_loopback() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo controller must bind to a loopback address",
            ));
        }
        if self.secret.is_empty() || self.secret.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo controller secret is empty or contains control characters",
            ));
        }
        if self.log_capacity == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo log capacity must be greater than zero",
            ));
        }
        Ok(())
    }
}

// Mihomo appends "/cache.db" to -d. Windows verbatim paths reject forward slashes.
fn add_mihomo_paths(command: &mut Command, working_dir: &Path, config: &Path) {
    command
        .arg("-d")
        .arg(dunce::simplified(working_dir))
        .arg("-f")
        .arg(dunce::simplified(config));
}

/// Spawn a child on Linux with `PR_SET_PDEATHSIG(SIGKILL)` from a dedicated
/// process-lifetime spawner thread.
///
/// Linux delivers `PR_SET_PDEATHSIG` when the *spawning thread* exits, not only
/// when the parent process exits. Routing normal-mode Mihomo spawns through a
/// single persistent spawner thread guarantees:
/// - If a short-lived worker thread (such as TUN recovery) spawns Mihomo and
///   exits, Mihomo stays alive while the daemon process is alive.
/// - If the daemon process crashes or is killed (`SIGKILL`), all daemon threads
///   die and the kernel immediately terminates the normal-mode Mihomo child.
#[cfg(target_os = "linux")]
fn spawn_with_parent_death_sigkill(command: Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt as _;
    use std::sync::{OnceLock, mpsc};

    type SpawnRequest = (Command, mpsc::SyncSender<io::Result<Child>>);
    static SPAWNER: OnceLock<mpsc::Sender<SpawnRequest>> = OnceLock::new();

    let tx = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SpawnRequest>();
        thread::Builder::new()
            .name("verge-linux-core-spawner".into())
            .spawn(move || {
                while let Ok((mut cmd, reply)) = rx.recv() {
                    let parent_pid = unsafe { libc::getpid() };
                    // SAFETY: Only async-signal-safe syscalls (`prctl`, `getppid`,
                    // `_exit`) execute in the child between `fork` and `exec`.
                    unsafe {
                        cmd.pre_exec(move || {
                            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                                return Err(io::Error::last_os_error());
                            }
                            if libc::getppid() != parent_pid {
                                libc::_exit(1);
                            }
                            Ok(())
                        });
                    }
                    let _ = reply.send(cmd.spawn());
                }
            })
            .expect("failed to spawn Linux core spawner thread");
        tx
    });

    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.send((command, reply_tx))
        .map_err(|_| io::Error::other("Linux core spawner thread exited"))?;
    reply_rx
        .recv()
        .map_err(|_| io::Error::other("Linux core spawner did not respond"))?
}

/// Normal-user Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
///
/// The handle is non-inheritable so only the daemon owns it: if the daemon crashes or is
/// terminated abnormally, the Windows kernel closes the handle and immediately terminates
/// the daemon-spawned Mihomo child (and any descendants) without requiring admin or helper.
#[cfg(windows)]
struct WindowsProcessJob(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl WindowsProcessJob {
    fn create() -> io::Result<Self> {
        use std::os::windows::io::FromRawHandle as _;
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::JobObjects::{
                CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        };

        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            let err = io::Error::last_os_error();
            unsafe {
                CloseHandle(raw);
            }
            return Err(err);
        }
        // SAFETY: `raw` is a newly created valid job handle owned exclusively by this process.
        Ok(Self(unsafe {
            std::os::windows::io::OwnedHandle::from_raw_handle(raw as _)
        }))
    }

    fn assign(&self, child: &mut Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::{
            Foundation::HANDLE, System::JobObjects::AssignProcessToJobObject,
        };

        let assigned = unsafe {
            AssignProcessToJobObject(
                self.0.as_raw_handle() as HANDLE,
                child.as_raw_handle() as HANDLE,
            )
        };
        if assigned == 0 {
            let err = io::Error::last_os_error();
            // If the child already exited before assignment, there is nothing left to reap.
            if matches!(child.try_wait(), Ok(Some(_))) {
                return Ok(());
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
        Ok(())
    }
}

pub(crate) fn ensure_rule_sets(
    binary: &Path,
    working_dir: &Path,
    path: &Path,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<(), AppError> {
    let yaml = std::fs::read_to_string(path).map_err(core_io_error)?;
    rule_readiness::check(
        binary,
        working_dir,
        &yaml,
        rule_readiness::DEFAULT_READINESS_TIMEOUT,
        cancelled,
    )
    .map_err(|error| AppError::new(ErrorCode::RuleSetsUnavailable, error.message))
}

pub fn validate_config_file(
    binary: &Path,
    working_dir: &Path,
    candidate: &Path,
) -> Result<(), AppError> {
    validate_config_file_with_timeout(
        binary,
        working_dir,
        candidate,
        Duration::from_secs(10),
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub(crate) fn validate_config_file_with_timeout(
    binary: &Path,
    working_dir: &Path,
    candidate: &Path,
    timeout: Duration,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<(), AppError> {
    if !candidate.is_file() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("candidate config does not exist: {}", candidate.display()),
        ));
    }
    let mut command = Command::new(binary);
    command.arg("-t");
    add_mihomo_paths(&mut command, working_dir, candidate);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(windows)]
    let validation_job = WindowsProcessJob::create().map_err(core_io_error)?;
    #[cfg(target_os = "linux")]
    let mut child = spawn_with_parent_death_sigkill(command).map_err(core_io_error)?;
    #[cfg(not(target_os = "linux"))]
    let mut child = command.spawn().map_err(core_io_error)?;
    #[cfg(windows)]
    validation_job.assign(&mut child).map_err(core_io_error)?;
    // A full pipe on either stream would stall validation.
    let stdout = child.stdout.take().expect("piped validation stdout");
    let stderr = child.stderr.take().expect("piped validation stderr");
    let stdout_reader = thread::spawn(move || validation_output(stdout));
    let stderr_reader = thread::spawn(move || validation_output(stderr));
    let deadline = Instant::now() + timeout;
    let check_deadline = || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(core_error("Mihomo configuration validation cancelled"));
        }
        if Instant::now() >= deadline {
            return Err(AppError::new(
                ErrorCode::ConfigValidationTimeout,
                crate::i18n::CONFIG_VALIDATION_TIMEOUT,
            ));
        }
        Ok(())
    };
    #[cfg(unix)]
    let (observed, cleanup, status) = {
        let observed = loop {
            match watchdog::exited(&child) {
                Ok(true) => break Ok(()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => break Err(core_io_error(error)),
                Ok(false) => {}
            }
            if let Err(error) = check_deadline() {
                break Err(error);
            }
            thread::sleep(Duration::from_millis(10));
        };
        // Kill descendants before reaping the leader or joining its output reader.
        let cleanup = watchdog::kill_group(&child).map_err(core_io_error);
        let status = child.wait().map_err(core_io_error);
        (observed, cleanup, status)
    };
    #[cfg(not(unix))]
    let (observed, cleanup, status) = {
        let observed = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(Some(status)),
                Ok(None) => {}
                Err(error) => break Err(core_io_error(error)),
            }
            if let Err(error) = check_deadline() {
                let _ = child.kill();
                break Err(error);
            }
            thread::sleep(Duration::from_millis(10));
        };
        #[cfg(windows)]
        drop(validation_job);
        let status = match observed {
            Ok(Some(status)) => Ok(status),
            Ok(None) => child.wait().map_err(core_io_error),
            Err(error) => {
                let _ = child.wait();
                let stdout = stdout_reader.join().unwrap_or_default();
                let stderr = stderr_reader.join().unwrap_or_default();
                return Err(validation_failure(error, &stdout, &stderr));
            }
        };
        (Ok::<(), AppError>(()), Ok::<(), AppError>(()), status)
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    observed.map_err(|error| validation_failure(error, &stdout, &stderr))?;
    cleanup?;
    let status = status?;
    if status.success() {
        return Ok(());
    }
    Err(validation_exit_error(&stdout, &stderr, status.code()))
}

fn validation_exit_error(stdout: &[u8], stderr: &[u8], code: Option<i32>) -> AppError {
    // Unix reports no exit code on a signal. Windows exposes the full NTSTATUS
    // as a signed integer, while ordinary Unix exit codes only use eight bits.
    let mut message = match code {
        None => "Mihomo validation terminated by a signal".to_owned(),
        Some(n) if n as u32 >= 0xC000_0000 => {
            let reason = if n as u32 == 0xC000_0005 {
                " (access violation)"
            } else {
                ""
            };
            format!("Mihomo validation exited with status {n} (0x{n:08X}){reason}")
        }
        Some(n) => {
            let detail = validation_diagnostics(stdout, stderr)
                .unwrap_or_else(|| format!("mihomo exited with status {n} without diagnostics"));
            return AppError::new(
                ErrorCode::CoreRejectedConfig,
                format!("Mihomo rejected candidate config: {detail}"),
            );
        }
    };
    if let Some(detail) = validation_diagnostics(stdout, stderr) {
        message.push_str(": ");
        message.push_str(&detail);
    }
    AppError::new(ErrorCode::ConfigValidationAborted, message)
}

// Only expose known database labels, never the validator's URL or input.
fn validation_failure(mut error: AppError, stdout: &[u8], stderr: &[u8]) -> AppError {
    if error.code != ErrorCode::ConfigValidationTimeout {
        return error;
    }
    for output in [stdout, stderr] {
        let log = String::from_utf8_lossy(output);
        for line in log.lines().rev() {
            let message = if line.contains("Can't find GeoSite.dat, start download")
                || line.contains("GeoSite.dat invalid, remove and download")
            {
                crate::i18n::GEOSITE_TIMEOUT
            } else if line.contains("Can't find GeoIP.dat, start download")
                || line.contains("GeoIP.dat invalid, remove and download")
            {
                crate::i18n::GEOIP_TIMEOUT
            } else if line.contains("Can't find MMDB, start download")
                || line.contains("MMDB invalid, remove and download")
            {
                crate::i18n::MMDB_TIMEOUT
            } else if line.contains("Download GeoSite.dat finish")
                || line.contains("Download GeoIP.dat finish")
            {
                break;
            } else {
                continue;
            };
            error.message = message.into();
            return error;
        }
    }
    error
}

// Keep the end of a verbose run, where the actual rejection usually appears.
fn validation_output(mut stream: impl Read) -> Vec<u8> {
    const LIMIT: usize = 64 * 1024;
    let mut tail = VecDeque::new();
    let mut buf = [0; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                tail.drain(..(tail.len() + n).saturating_sub(LIMIT));
                tail.extend(&buf[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break, // Keep any diagnostics already read.
        }
    }
    tail.into()
}

fn validation_detail(line: &str) -> String {
    // Logrus quotes and escapes the message. Decode before stripping quoted
    // values and URLs, otherwise an escaped quote can hide the end of a URL.
    let msg = line.split_once("msg=").map_or(line, |(_, msg)| msg.trim());
    let decoded = serde_json::from_str::<String>(msg);
    let detail = decoded.as_deref().unwrap_or(msg);
    // Keep the rule index and diagnosis without echoing the original rule.
    let summary = match detail.split_once("] [") {
        Some((index, rule)) if index.starts_with("rules[") => {
            let reason = rule
                .rsplit_once("] error: ")
                .map_or("invalid rule", |(_, why)| why);
            format!("{index}]: {reason}")
        }
        _ => detail.to_owned(),
    };
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    let safe = crate::application::redact_sensitive_text(&summary, "", &[&home]);
    crate::config::quarantine::sanitize_log_reason(&safe)
}

fn validation_diagnostics(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    let mut reasons = Vec::new();
    for line in stdout.lines().chain(stderr.lines()).map(str::trim) {
        if !line
            .split_whitespace()
            .any(|field| matches!(field, "level=error" | "level=fatal" | "level=panic"))
        {
            continue;
        }
        let detail = validation_detail(line);
        if !reasons.contains(&detail) {
            reasons.push(detail);
            if reasons.len() == 3 {
                break;
            }
        }
    }
    if !reasons.is_empty() {
        return Some(reasons.join("; "));
    }
    // Plain stderr was supported before parsing structured Mihomo logs.
    stderr
        .lines()
        .map(str::trim)
        .find(|line| {
            !line.is_empty() && !line.contains("level=") && !line.starts_with("configuration file ")
        })
        .map(validation_detail)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoreHealth {
    pub version: String,
}

pub fn probe_health(
    controller: SocketAddr,
    secret: &str,
    timeout: Duration,
) -> Result<CoreHealth, AppError> {
    let transport = TcpControllerTransport::new(controller, secret, timeout)?;
    let version = MihomoClient::new(transport).version()?;
    Ok(CoreHealth { version })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupervisorState {
    Stopped,
    Running {
        pid: u32,
    },
    Backoff {
        attempt: u32,
        retry_at: Instant,
    },
    Failed {
        attempts: u32,
        last_code: Option<i32>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupervisorEvent {
    Started {
        pid: u32,
    },
    Exited {
        code: Option<i32>,
    },
    RestartScheduled {
        attempt: u32,
        delay: Duration,
    },
    Stopped,
    Failed {
        attempts: u32,
        last_code: Option<i32>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoreLogLine {
    pub stream: LogStream,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LogStream {
    Stdout,
    Stderr,
}

#[derive(Debug)]
struct LogBufferState {
    auth: AuthMonitor,
    next_seq: u64,
    entries: VecDeque<(u64, CoreLogLine)>,
}

#[derive(Clone, Debug)]
struct LogBuffer {
    capacity: usize,
    lines: Arc<Mutex<LogBufferState>>,
}

impl LogBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            lines: Arc::new(Mutex::new(LogBufferState {
                auth: Default::default(),
                next_seq: 0,
                entries: VecDeque::with_capacity(capacity),
            })),
        }
    }

    fn attach<R>(&self, reader: R, stream: LogStream) -> thread::JoinHandle<()>
    where
        R: Read + Send + 'static,
    {
        let lines = Arc::clone(&self.lines);
        let capacity = self.capacity;
        thread::spawn(move || {
            for message in BufReader::new(reader).lines().map_while(Result::ok) {
                let mut state = lines.lock().expect("core log buffer mutex poisoned");
                state.auth.observe(&message);
                let message = match crate::application::redact_sensitive_text(&message, "", &[]) {
                    std::borrow::Cow::Owned(masked) => masked,
                    std::borrow::Cow::Borrowed(_) => message,
                };
                state.next_seq = state.next_seq.saturating_add(1);
                let seq = state.next_seq;
                if state.entries.len() == capacity {
                    state.entries.pop_front();
                }
                state
                    .entries
                    .push_back((seq, CoreLogLine { stream, message }));
            }
        })
    }

    fn snapshot(&self) -> Vec<CoreLogLine> {
        self.lines
            .lock()
            .expect("core log buffer mutex poisoned")
            .entries
            .iter()
            .map(|(_, line)| line.clone())
            .collect()
    }

    fn since(&self, cursor: u64) -> (Vec<CoreLogLine>, u64) {
        let state = self.lines.lock().expect("core log buffer mutex poisoned");
        let items = state
            .entries
            .iter()
            .filter(|(seq, _)| *seq > cursor)
            .map(|(_, line)| line.clone())
            .collect();
        (items, state.next_seq)
    }
}

// Only the expected configuration is reusable. Never cache live probe results.
struct HealthConfig {
    len: u64,
    modified: Option<std::time::SystemTime>,
    listener: Option<port_guard::ConfiguredProxyListener>,
    #[cfg(unix)]
    controller: Option<(SocketAddr, String)>,
    #[cfg(unix)]
    tun_device: Option<String>,
}

#[cfg(unix)]
fn external_controller(
    value: &serde_yaml::Value,
) -> Result<Option<(SocketAddr, String)>, AppError> {
    let Some(address) = value
        .get("external-controller")
        .and_then(serde_yaml::Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let mut address: SocketAddr = address
        .parse()
        .map_err(|_| core_error("invalid external controller address"))?;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let secret = value
        .get("secret")
        .and_then(serde_yaml::Value::as_str)
        .unwrap_or_default();
    Ok(Some((address, secret.to_owned())))
}

pub struct CoreSupervisor {
    config: MihomoConfig,
    config_path: PathBuf,
    health_config: Mutex<Option<Arc<HealthConfig>>>,
    #[cfg(unix)]
    internal_socket: Option<PathBuf>,
    child: Option<Child>,
    #[cfg(unix)]
    tun_fd: Option<std::os::fd::OwnedFd>,
    #[cfg(unix)]
    lifeline: Option<std::os::unix::net::UnixStream>,
    #[cfg(unix)]
    leased_child: bool,
    #[cfg(windows)]
    child_job: Option<WindowsProcessJob>,
    #[cfg(windows)]
    managed_helper_pipe: Option<PathBuf>,
    #[cfg(windows)]
    managed_lease: Option<crate::platform::TunLease>,
    state: SupervisorState,
    last_stopped_pid: Option<u32>,
    error_lang: crate::i18n::Lang,
    restart_attempts: u32,
    generation: u64,
    events: VecDeque<SupervisorEvent>,
    logs: LogBuffer,
    log_readers: Vec<thread::JoinHandle<()>>,
}

impl CoreSupervisor {
    pub fn new(config: MihomoConfig, config_path: PathBuf) -> Result<Self, AppError> {
        config.validate()?;
        if !config_path.is_file() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("Mihomo config does not exist: {}", config_path.display()),
            ));
        }
        let logs = LogBuffer::new(config.log_capacity);
        Ok(Self {
            config,
            config_path,
            health_config: Mutex::new(None),
            #[cfg(unix)]
            internal_socket: None,
            child: None,
            #[cfg(unix)]
            tun_fd: None,
            #[cfg(unix)]
            lifeline: None,
            #[cfg(unix)]
            leased_child: false,
            #[cfg(windows)]
            child_job: None,
            #[cfg(windows)]
            managed_helper_pipe: None,
            #[cfg(windows)]
            managed_lease: None,
            state: SupervisorState::Stopped,
            last_stopped_pid: None,
            error_lang: crate::i18n::Lang::En,
            restart_attempts: 0,
            generation: 0,
            events: VecDeque::new(),
            logs,
            log_readers: Vec::new(),
        })
    }

    pub fn set_internal_socket(&mut self, #[allow(unused_variables)] path: PathBuf) {
        #[cfg(unix)]
        {
            self.internal_socket = Some(path);
            *self.health_config.get_mut().unwrap() = None;
        }
    }

    #[cfg(unix)]
    pub(crate) fn set_tun_fd(&mut self, fd: Option<std::os::fd::OwnedFd>) {
        self.tun_fd = fd;
    }

    #[cfg(windows)]
    pub(crate) fn set_managed_helper_pipe(&mut self, pipe: Option<PathBuf>) {
        self.managed_helper_pipe = pipe;
    }

    #[cfg(windows)]
    pub(crate) fn discard_replaced_helper_pipe(&mut self) {
        // A verified replacement service has already stopped the old job.
        // stop() still performs normal local teardown and handles live pipes.
        self.managed_lease.take_if(|lease| !lease.connected());
    }

    pub fn state(&self) -> &SupervisorState {
        &self.state
    }

    pub(crate) fn set_error_language(&mut self, lang: crate::i18n::Lang) {
        self.error_lang = lang;
    }

    pub(crate) fn running_pid(&self) -> Option<u32> {
        match self.state {
            SupervisorState::Running { pid } => Some(pid),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_running_pid(&mut self, pid: u32) {
        self.state = SupervisorState::Running { pid };
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_test_managed_tun(&mut self, device: &str) {
        self.set_test_running_pid(std::process::id());
        self.managed_lease = Some(crate::platform::TunLease::managed_marker(device));
    }

    fn includes_watchdog_children(&self) -> bool {
        #[cfg(unix)]
        {
            self.leased_child
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    pub(crate) fn verify_proxy_port(
        &self,
        host: &str,
        port: u16,
        lang: crate::i18n::Lang,
    ) -> Result<(), AppError> {
        let Some(pid) = self.running_pid() else {
            return Err(core_error("Mihomo core is not running"));
        };
        port_guard::verify_proxy_listener_owned(
            host,
            port,
            pid,
            self.includes_watchdog_children(),
            lang,
        )
    }

    fn verify_configured_proxy_listener(
        &self,
        listener: Option<&port_guard::ConfiguredProxyListener>,
    ) -> Result<(), AppError> {
        if let Some(listener) = listener {
            self.verify_proxy_port(
                &listener.bind_ip.to_string(),
                listener.port,
                self.error_lang,
            )?;
        }
        Ok(())
    }

    pub(crate) fn tailscale_monitor(&self) -> AuthMonitor {
        self.logs
            .lines
            .lock()
            .expect("core log buffer mutex poisoned")
            .auth
            .clone()
    }

    pub fn logs(&self) -> Vec<CoreLogLine> {
        self.logs.snapshot()
    }

    pub fn logs_since(&self, cursor: u64) -> (Vec<CoreLogLine>, u64) {
        self.logs.since(cursor)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn validate_candidate(&self, candidate: &Path) -> Result<(), AppError> {
        validate_config_file(&self.config.binary, &self.config.working_dir, candidate)
    }

    pub fn apply_config(&mut self, config_path: &Path) -> Result<(), AppError> {
        if !config_path.is_file() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("Mihomo config does not exist: {}", config_path.display()),
            ));
        }
        self.stop()?;
        config_path.clone_into(&mut self.config_path);
        self.start()
    }

    fn health_config(&self) -> Result<Arc<HealthConfig>, AppError> {
        let metadata = std::fs::metadata(&self.config_path).map_err(core_io_error)?;
        let modified = metadata.modified().ok();
        let mut cache = self.health_config.lock().unwrap();
        if let Some(config) = cache.as_ref()
            && modified.is_some()
            && config.modified == modified
            && config.len == metadata.len()
        {
            return Ok(Arc::clone(config));
        }

        let yaml = std::fs::read_to_string(&self.config_path).map_err(core_io_error)?;
        let value: serde_yaml::Value =
            serde_yaml::from_str(&yaml).map_err(|_| core_error("invalid runtime config"))?;
        let config = Arc::new(HealthConfig {
            len: metadata.len(),
            modified,
            listener: port_guard::configured_listener(&value),
            #[cfg(unix)]
            controller: if self.internal_socket.is_some() {
                external_controller(&value)?
            } else {
                None
            },
            #[cfg(unix)]
            tun_device: value
                .get("tun")
                .filter(|tun| tun["enable"].as_bool() == Some(true))
                .and_then(|tun| tun.get("device"))
                .and_then(serde_yaml::Value::as_str)
                .map(str::to_owned),
        });
        *cache = Some(Arc::clone(&config));
        Ok(config)
    }

    pub fn health(&self, timeout: Duration) -> Result<CoreHealth, AppError> {
        #[cfg(unix)]
        if let Some(path) = &self.internal_socket {
            let transport = TcpControllerTransport::unix(path.clone(), timeout)?;
            let mut client = MihomoClient::new(transport);
            let health = CoreHealth {
                version: client.version()?,
            };
            // The Unix listener can be healthy even when the external TCP port failed to bind.
            let config = self.health_config()?;
            if let Some((address, secret)) = &config.controller {
                let endpoint = ControllerEndpoint::Tcp(*address);
                let mut stream = endpoint.connect(timeout).map_err(core_io_error)?;
                use std::io::Write as _;
                write!(stream, "GET /version HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {secret}\r\nConnection: close\r\n\r\n").map_err(core_io_error)?;
                let mut response = String::new();
                stream
                    .read_to_string(&mut response)
                    .map_err(core_io_error)?;
                if !response.starts_with("HTTP/1.1 200 ") && !response.starts_with("HTTP/1.0 200 ")
                {
                    return Err(core_error("external controller health check failed"));
                }
            }
            if let Some(device) = config.tun_device.as_deref() {
                client.verify_tun(device)?;
            }
            self.verify_configured_proxy_listener(config.listener.as_ref())?;
            return Ok(health);
        }
        let health = probe_health(self.config.controller, &self.config.secret, timeout)?;
        self.verify_configured_proxy_listener(self.health_config()?.listener.as_ref())?;
        // On Windows REST and the proxy port can be ready before Wintun.
        // Keep managed reloads in the caller's bounded health retry loop
        // until the leased adapter is visible to the runtime poll as well.
        #[cfg(windows)]
        if let Some(lease) = &self.managed_lease {
            let transport =
                TcpControllerTransport::new(self.config.controller, &self.config.secret, timeout)?;
            MihomoClient::new(transport).verify_tun(&lease.device)?;
        }
        Ok(health)
    }

    pub fn start(&mut self) -> Result<(), AppError> {
        #[cfg(windows)]
        let managed_running = self.managed_lease.is_some();
        #[cfg(not(windows))]
        let managed_running = false;
        if self.child.is_some() || managed_running {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Mihomo is already running",
            ));
        }
        *self.health_config.get_mut().unwrap() = None;
        if let Some(listener) = port_guard::configured_proxy_listener_from_file(&self.config_path)?
        {
            port_guard::ensure_port_available_for_start(
                listener.bind_ip,
                listener.port,
                self.last_stopped_pid,
                self.error_lang,
            )?;
        }
        #[cfg(windows)]
        if let Some(pipe) = self.managed_helper_pipe.clone() {
            self.logs
                .lines
                .lock()
                .expect("core log buffer mutex poisoned")
                .auth = Default::default();
            let lease = crate::platform::TunLease::start_managed_core(
                &pipe,
                &self.config.binary,
                &self.config.working_dir,
                &self.config_path,
            )?;
            let pid = lease.pid;
            self.managed_lease = Some(lease);
            self.generation = self.generation.saturating_add(1);
            self.state = SupervisorState::Running { pid };
            self.events.push_back(SupervisorEvent::Started { pid });
            return Ok(());
        }
        self.logs
            .lines
            .lock()
            .expect("core log buffer mutex poisoned")
            .auth = Default::default();
        #[cfg(unix)]
        let mut command = if let Some(fd) = &self.tun_fd {
            let (command, lifeline) =
                watchdog::command(&self.config.binary, fd).map_err(core_io_error)?;
            self.lifeline = Some(lifeline);
            command
        } else {
            Command::new(&self.config.binary)
        };
        #[cfg(not(unix))]
        let mut command = {
            let mut command = Command::new(&self.config.binary);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt as _;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            command
        };
        add_mihomo_paths(&mut command, &self.config.working_dir, &self.config_path);
        #[cfg(windows)]
        let job = WindowsProcessJob::create().map_err(core_io_error)?;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "linux")]
        let mut child = if self.tun_fd.is_none() {
            spawn_with_parent_death_sigkill(command).map_err(core_io_error)?
        } else {
            command.spawn().map_err(core_io_error)?
        };
        #[cfg(not(target_os = "linux"))]
        let mut child = command.spawn().map_err(core_io_error)?;
        #[cfg(windows)]
        job.assign(&mut child).map_err(core_io_error)?;
        if let Some(stdout) = child.stdout.take() {
            self.log_readers
                .push(self.logs.attach(stdout, LogStream::Stdout));
        }
        if let Some(stderr) = child.stderr.take() {
            self.log_readers
                .push(self.logs.attach(stderr, LogStream::Stderr));
        }
        let pid = child.id();
        #[cfg(unix)]
        {
            self.leased_child = self.tun_fd.is_some();
        }
        #[cfg(windows)]
        {
            self.child_job = Some(job);
        }
        self.child = Some(child);
        self.generation = self.generation.saturating_add(1);
        self.state = SupervisorState::Running { pid };
        self.events.push_back(SupervisorEvent::Started { pid });
        Ok(())
    }

    pub fn poll(&mut self, now: Instant) -> Result<(), AppError> {
        if let SupervisorState::Backoff { retry_at, .. } = self.state
            && now >= retry_at
        {
            self.start()?;
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(lease) = &self.managed_lease {
            if lease.connected() {
                return Ok(());
            }
            if let Some(dead) = self.managed_lease.take() {
                let _ = dead.release();
            }
            self.handle_exit(None, now);
            return Ok(());
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(());
        };
        #[cfg(unix)]
        if self.leased_child {
            if !watchdog::exited(child).map_err(core_io_error)? {
                return Ok(());
            }
            watchdog::kill_group(child).map_err(core_io_error)?;
        }
        let Some(status) = child.try_wait().map_err(core_io_error)? else {
            return Ok(());
        };
        self.child = None;
        #[cfg(unix)]
        {
            self.leased_child = false;
            self.lifeline = None;
        }
        #[cfg(windows)]
        {
            self.child_job = None;
        }
        self.finish_log_readers();
        self.handle_exit(status.code(), now);
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), AppError> {
        if let Some(pid) = self.running_pid() {
            self.last_stopped_pid = Some(pid);
        }
        #[cfg(windows)]
        if let Some(lease) = self.managed_lease.take() {
            let result = lease.release();
            self.finish_stop();
            return result;
        }
        #[cfg(unix)]
        {
            self.lifeline = None;
            if self.leased_child {
                let result = self
                    .child
                    .as_mut()
                    .map(|child| watchdog::stop_group(child, self.config.stop_timeout))
                    .transpose()
                    .map_err(core_io_error);
                result?;
                self.child = None;
                self.leased_child = false;
                self.finish_stop();
                return Ok(());
            }
        }
        if let Some(mut child) = self.child.take()
            && child.try_wait().map_err(core_io_error)?.is_none()
        {
            #[cfg(unix)]
            {
                if let Err(error) = request_termination(child.id()) {
                    let _ = child.kill();
                    let _ = child.wait();
                    self.finish_stop();
                    return Err(error);
                }
                let deadline = Instant::now() + self.config.stop_timeout;
                while Instant::now() < deadline {
                    if child.try_wait().map_err(core_io_error)?.is_some() {
                        self.finish_stop();
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            }
            let kill_result = child.kill().map_err(core_io_error);
            #[cfg(windows)]
            {
                self.child_job = None;
            }
            kill_result?;
            child.wait().map_err(core_io_error)?;
        }
        self.finish_stop();
        Ok(())
    }

    pub fn drain_events(&mut self) -> impl Iterator<Item = SupervisorEvent> + '_ {
        self.events.drain(..)
    }

    fn finish_stop(&mut self) {
        #[cfg(unix)]
        {
            self.lifeline = None;
        }
        #[cfg(windows)]
        {
            self.child_job = None;
        }
        self.finish_log_readers();
        self.restart_attempts = 0;
        self.state = SupervisorState::Stopped;
        self.events.push_back(SupervisorEvent::Stopped);
    }

    fn finish_log_readers(&mut self) {
        for reader in self.log_readers.drain(..) {
            let _ = reader.join();
        }
    }

    fn handle_exit(&mut self, code: Option<i32>, now: Instant) {
        self.events.push_back(SupervisorEvent::Exited { code });
        self.restart_attempts += 1;
        if self.restart_attempts > self.config.max_restarts {
            self.state = SupervisorState::Failed {
                attempts: self.restart_attempts,
                last_code: code,
            };
            self.events.push_back(SupervisorEvent::Failed {
                attempts: self.restart_attempts,
                last_code: code,
            });
            return;
        }
        let multiplier = 1_u32 << self.restart_attempts.saturating_sub(1).min(8);
        let delay = self.config.restart_backoff.saturating_mul(multiplier);
        self.state = SupervisorState::Backoff {
            attempt: self.restart_attempts,
            retry_at: now + delay,
        };
        self.events.push_back(SupervisorEvent::RestartScheduled {
            attempt: self.restart_attempts,
            delay,
        });
    }
}

impl Drop for CoreSupervisor {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[cfg(unix)]
fn request_termination(pid: u32) -> Result<(), AppError> {
    let status = Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(core_io_error)?;
    if status.success() {
        Ok(())
    } else {
        Err(core_error("failed to send SIGTERM to Mihomo"))
    }
}

fn core_io_error(error: io::Error) -> AppError {
    core_error(error.to_string())
}

fn core_error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::CoreUnavailable, message)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::Write,
        net::TcpListener,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_process_job_reaps_child_and_descendants_when_job_closes() {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let job = WindowsProcessJob::create().unwrap();
        let mut child = Command::new("cmd.exe")
            .args(["/C", "echo ready & ping -n 30 127.0.0.1 >NUL"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        job.assign(&mut child).unwrap();

        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut ready = String::new();
        stdout.read_line(&mut ready).unwrap();
        assert!(ready.contains("ready"));
        assert!(child.try_wait().unwrap().is_none());

        // Dropping the job closes the last handle, mirroring abnormal daemon termination.
        drop(job);

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "assigned child survived job close"
            );
            thread::sleep(Duration::from_millis(20));
        }

        // Stdout pipe must also reach EOF once descendants (ping.exe) are terminated.
        let mut rest = Vec::new();
        stdout.read_to_end(&mut rest).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_normal_mode_supervisor_attaches_job_and_clears_on_stop() {
        let directory = TestDir::new("win-job-supervisor");
        let candidate = directory.0.join("config.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        let script = directory.0.join("fake-mihomo.cmd");
        fs::write(&script, "@echo off\r\nping -n 30 127.0.0.1 >NUL\r\n").unwrap();

        let mut settings = config(&directory.0);
        settings.binary = script;
        let mut supervisor = CoreSupervisor::new(settings, candidate).unwrap();
        supervisor.start().unwrap();
        assert!(supervisor.child_job.is_some());
        supervisor.stop().unwrap();
        assert!(supervisor.child_job.is_none());
        assert_eq!(supervisor.state(), &SupervisorState::Stopped);
    }

    #[cfg(windows)]
    #[test]
    fn mihomo_receives_dos_paths_for_verbatim_drive_paths() {
        let dir = Path::new(r"\\?\C:\Users\verge\Application Support\mihomo");
        let mut command = Command::new("verge-mihomo.exe");
        add_mihomo_paths(&mut command, dir, &dir.join("config.yaml"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            [
                "-d",
                r"C:\Users\verge\Application Support\mihomo",
                "-f",
                r"C:\Users\verge\Application Support\mihomo\config.yaml",
            ]
        );
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("verge-core-{name}-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn config(directory: &Path) -> MihomoConfig {
        #[cfg(unix)]
        let binary = PathBuf::from("/bin/sh");
        #[cfg(not(unix))]
        let binary = std::env::current_exe().unwrap();
        MihomoConfig {
            binary,
            working_dir: directory.to_owned(),
            controller: "127.0.0.1:9090".parse().unwrap(),
            secret: "test-secret".into(),
            max_restarts: 0,
            restart_backoff: Duration::from_millis(1),
            stop_timeout: Duration::from_millis(200),
            log_capacity: 2,
        }
    }

    #[test]
    fn health_config_reuses_unchanged_metadata_and_reloads_changed_yaml() {
        let directory = TestDir::new("health-config");
        let path = directory.0.join("config.yaml");
        fs::write(
            &path,
            "mixed-port: 7890
external-controller: 0.0.0.0:9090
secret: test
tun: {enable: true, device: utun7}
",
        )
        .unwrap();
        let mut supervisor = CoreSupervisor::new(config(&directory.0), path.clone()).unwrap();
        supervisor.set_internal_socket(directory.0.join("controller.sock"));
        let first = supervisor.health_config().unwrap();
        assert!(Arc::ptr_eq(&first, &supervisor.health_config().unwrap()));
        assert_eq!(first.listener.as_ref().unwrap().port, 7890);
        #[cfg(unix)]
        {
            assert_eq!(
                first.controller,
                Some(("127.0.0.1:9090".parse().unwrap(), "test".into()))
            );
            assert_eq!(first.tun_device.as_deref(), Some("utun7"));
        }
        fs::write(&path, "mixed-port: 7891\n").unwrap();
        let updated = supervisor.health_config().unwrap();
        assert_eq!(updated.listener.as_ref().unwrap().port, 7891);
        #[cfg(unix)]
        assert!(updated.controller.is_none() && updated.tun_device.is_none());
        fs::write(&path, "mixed-port: [").unwrap();
        assert!(supervisor.health_config().is_err());
    }

    #[test]
    #[ignore = "requires MIHOMO_BIN"]
    fn pinned_rule_sets_verify_native_download_and_offline_reuse() {
        let binary = PathBuf::from(std::env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN"));
        let dir = TestDir::new("native-rule-sets");
        let path = dir.0.join("rulesets");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("local.yaml"), "rules:\n  - '+.local.test'\n").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let yaml = format!(
            r#"mode: rule
proxies:
  - {{ name: Relay, type: http, server: 127.0.0.1, port: {port} }}
proxy-groups:
  - {{ name: Download, type: select, proxies: [Relay] }}
rule-providers:
  local:
    type: file
    behavior: domain
    path: rulesets/local.yaml
  embedded:
    type: inline
    behavior: classical
    payload: ['DOMAIN-SUFFIX,internal.test']
  sample:
    type: http
    behavior: domain
    format: yaml
    url: http://catalog.invalid/rules.yaml
    proxy: Download
    path: rulesets/sample.yaml
    interval: 86400
rules:
  - RULE-SET,local,DIRECT
  - RULE-SET,embedded,DIRECT
  - RULE-SET,sample,REJECT
  - MATCH,DIRECT
"#
        );
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut read_request = || {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                loop {
                    let mut header = String::new();
                    assert!(reader.read_line(&mut header).unwrap() > 0);
                    if header.trim().is_empty() {
                        break;
                    }
                }
                line
            };
            assert!(read_request().starts_with("CONNECT catalog.invalid:80 "));
            stream
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .unwrap();
            assert!(read_request().starts_with("GET /rules.yaml "));
            let body = "payload:\n  - '+.sample.test'\n";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        rule_readiness::ensure_ready(&binary, &dir.0, &yaml).unwrap();
        worker.join().unwrap();
        assert!(
            fs::read_to_string(path.join("sample.yaml"))
                .unwrap()
                .contains("sample.test")
        );
        rule_readiness::ensure_ready(&binary, &dir.0, &yaml).unwrap();
        assert!(!dir.0.join("cache.db").exists());
        let broken = yaml.replace("DOMAIN-SUFFIX,internal.test", "BOGUS,internal.test");
        let candidate = dir.0.join("candidate.yaml");
        fs::write(&candidate, broken).unwrap();
        assert_eq!(
            ensure_rule_sets(
                &binary,
                &dir.0,
                &candidate,
                &std::sync::atomic::AtomicBool::new(false)
            )
            .unwrap_err()
            .code,
            ErrorCode::RuleSetsUnavailable
        );
        assert!(
            fs::read_to_string(path.join("sample.yaml"))
                .unwrap()
                .contains("sample.test")
        );
    }

    #[test]
    #[cfg(unix)]
    fn validation_uses_arguments_without_a_shell() {
        let directory = TestDir::new("validation");
        let candidate = directory.0.join("profile with spaces.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        validate_config_file(Path::new("/usr/bin/true"), &directory.0, &candidate).unwrap();

        let error = validate_config_file(Path::new("/usr/bin/false"), &directory.0, &candidate)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::CoreRejectedConfig);
    }

    #[test]
    #[cfg(unix)]
    fn validation_surfaces_stdout_diagnostics() {
        use std::os::unix::fs::PermissionsExt;
        let directory = TestDir::new("validation-stdout");
        let candidate = directory.0.join("config.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        // Mihomo logs `-t` diagnostics on stdout, not stderr.
        let script = directory.0.join("validator.sh");
        fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' 'time=\"now\" level=error msg=\"proxy 0: unsupport proxy type: nope\"'\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let error = validate_config_file(&script, &directory.0, &candidate).unwrap_err();
        assert_eq!(error.code, ErrorCode::CoreRejectedConfig);
        assert!(
            error.message.contains("unsupport proxy type: nope"),
            "stdout diagnostics must reach the error, got: {}",
            error.message
        );
    }

    #[test]
    fn validation_distinguishes_abnormal_exit_from_yaml_rejection() {
        let crash = validation_exit_error(b"", b"", Some(-1073741819));
        assert_eq!(crash.code, ErrorCode::ConfigValidationAborted);
        assert!(crash.message.contains("-1073741819 (0xC0000005)"));
        assert!(crash.message.contains("access violation"));
        let signal = validation_exit_error(b"", b"unexpected termination", None);
        assert_eq!(signal.code, ErrorCode::ConfigValidationAborted);
        assert!(signal.message.contains("unexpected termination"));
        let rejected = validation_exit_error(b"", b"bad input", Some(1));
        assert_eq!(rejected.code, ErrorCode::CoreRejectedConfig);
        assert!(rejected.message.contains("bad input"));
    }

    #[test]
    fn validation_diagnostics_keep_the_cause_and_redact_inputs() {
        let log = br#"time="now" level=error msg="rules[52] [DOMAIN,private.invalid,DIRECT] error: can't download MMDB: Get \"https://example.invalid/private?token=sample\": connection refused""#;
        let reason = validation_diagnostics(log, log).unwrap();
        assert_eq!(reason.matches("rules[52]").count(), 1);
        assert!(reason.contains("can't download MMDB"));
        assert!(reason.contains("connection refused"));
        assert!(!reason.contains("private"));
        assert!(!reason.contains("sample"));
        assert_eq!(
            validation_diagnostics(b"level=info msg=init", b"invalid YAML on line 3").unwrap(),
            "invalid YAML on line 3"
        );
        assert_eq!(
            validation_diagnostics(b"level=fatal msg=\"failed to parse rules\"", b"").unwrap(),
            "failed to parse rules"
        );
        let empty =
            validation_exit_error(b"configuration file example.yaml test failed", b"", Some(2))
                .message;
        assert!(empty.contains("status 2") && !empty.contains("example.yaml"));
    }

    #[test]
    fn geo_timeout_reports_only_the_pending_database() {
        let timeout = AppError::new(
            ErrorCode::ConfigValidationTimeout,
            crate::i18n::CONFIG_VALIDATION_TIMEOUT,
        );
        let log = b"Can't find GeoIP.dat, start download\nDownload GeoIP.dat finish\nCan't find GeoSite.dat, start download\nhttps://example.invalid/";
        let error = validation_failure(timeout.clone(), log, b"");
        assert_eq!(error.message, crate::i18n::GEOSITE_TIMEOUT);
        assert!(
            crate::i18n::operation_error_message(crate::i18n::Lang::ZhCn, &error)
                .contains("GeoSite")
        );
        assert_eq!(
            validation_failure(
                timeout.clone(),
                b"Can't find GeoSite.dat, start download\nDownload GeoSite.dat finish",
                b""
            ),
            timeout
        );
        assert_eq!(
            validation_failure(timeout, b"", b"MMDB invalid, remove and download").message,
            crate::i18n::MMDB_TIMEOUT
        );
    }

    #[test]
    fn validation_keeps_late_errors_in_bounded_output() {
        let mut bytes = vec![b'x'; 128 * 1024];
        bytes.extend_from_slice(b"\nlevel=error msg=\"bad proxy type\"\n");
        let captured = validation_output(&bytes[..]);
        assert_eq!(captured.len(), 64 * 1024);
        assert_eq!(
            validation_diagnostics(&captured, b"").unwrap(),
            "bad proxy type"
        );
    }

    #[test]
    #[cfg(unix)]
    fn validation_timeout_reaps_child_and_closes_inherited_output() {
        use std::os::unix::fs::PermissionsExt;
        let directory = TestDir::new("validation-timeout");
        let candidate = directory.0.join("config.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        let script = directory.0.join("validator.sh");
        let pid_file = directory.0.join("pid");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' $$ > '{}'\n/bin/sleep 60 &\nwait\n",
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let start = Instant::now();
        let error = validate_config_file_with_timeout(
            &script,
            &directory.0,
            &candidate,
            Duration::from_secs(2),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigValidationTimeout);
        assert!(error.message.contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(5));
        let pid: i32 = fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }

    #[test]
    #[cfg(unix)]
    fn supervisor_recovers_when_leased_watchdog_is_killed_or_stuck() {
        use std::os::{
            fd::AsRawFd,
            unix::{net::UnixStream, process::CommandExt},
        };
        for crash in [true, false] {
            let directory = TestDir::new("watchdog-failure");
            let candidate = directory.0.join("config.yaml");
            fs::write(&candidate, "mode: rule\n").unwrap();
            let ready = directory.0.join("ready");
            let (source, mut peer) = UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut command = Command::new("/bin/sh");
            command
                .args([
                    "-c",
                    "/bin/sleep 60 & printf ready > \"$1\"; wait",
                    "watchdog",
                ])
                .arg(&ready)
                .process_group(0)
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            unsafe {
                command.pre_exec(move || {
                    if libc::dup2(source.as_raw_fd(), 3) < 0 || libc::fcntl(3, libc::F_SETFD, 0) < 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut child = command.spawn().unwrap();
            drop(command);
            let mut supervisor = CoreSupervisor::new(config(&directory.0), candidate).unwrap();
            supervisor.log_readers.push(
                supervisor
                    .logs
                    .attach(child.stdout.take().unwrap(), LogStream::Stdout),
            );
            supervisor.leased_child = true;
            supervisor.state = SupervisorState::Running { pid: child.id() };
            supervisor.child = Some(child);
            let deadline = Instant::now() + Duration::from_secs(3);
            while !ready.exists() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            }
            let pid = supervisor.child.as_ref().unwrap().id() as i32;
            assert_eq!(
                unsafe { libc::kill(pid, if crash { libc::SIGKILL } else { libc::SIGSTOP }) },
                0
            );
            let start = Instant::now();
            if crash {
                while matches!(supervisor.state(), SupervisorState::Running { .. }) {
                    supervisor.poll(Instant::now()).unwrap();
                    assert!(start.elapsed() < Duration::from_secs(3));
                    thread::sleep(Duration::from_millis(10));
                }
            } else {
                supervisor.stop().unwrap();
            }
            assert_eq!(peer.read(&mut [0]).unwrap(), 0, "orphan retained device");
            assert!(start.elapsed() < Duration::from_secs(3));
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        }
    }

    #[test]
    fn config_rejects_non_loopback_controller_and_header_injection() {
        let directory = TestDir::new("unsafe-controller");
        let mut settings = config(&directory.0);
        settings.controller = "192.0.2.1:9090".parse().unwrap();
        assert_eq!(
            settings.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );

        settings.controller = "127.0.0.1:9090".parse().unwrap();
        settings.secret = "secret\r\nInjected: true".into();
        assert_eq!(
            settings.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn health_probe_requires_loopback_and_parses_version() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 128];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let size = stream.read(&mut chunk).unwrap();
                if size == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..size]);
            }
            let request = String::from_utf8_lossy(&request);
            assert!(request.contains("Authorization: Bearer test-secret"));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"version\":\"1.2.3\"}",
                )
                .unwrap();
        });

        let health = probe_health(address, "test-secret", Duration::from_secs(1)).unwrap();
        server.join().unwrap();
        assert_eq!(health.version, "1.2.3");
    }

    #[test]
    #[cfg(unix)]
    fn supervisor_captures_bounded_logs_and_detects_exit() {
        let directory = TestDir::new("logs");
        let candidate = directory.0.join("config.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        let mut supervisor = CoreSupervisor::new(config(&directory.0), candidate).unwrap();
        supervisor.config.binary = PathBuf::from("/bin/sh");
        supervisor.config_path = PathBuf::from("-c");
        supervisor.config.working_dir = directory.0.clone();

        let mut child = Command::new("/bin/sh")
            .args(["-c", "printf 'one\\ntwo\\nbad\\n' >&2"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        supervisor.log_readers.push(
            supervisor
                .logs
                .attach(child.stdout.take().unwrap(), LogStream::Stdout),
        );
        supervisor.log_readers.push(
            supervisor
                .logs
                .attach(child.stderr.take().unwrap(), LogStream::Stderr),
        );
        child.wait().unwrap();
        supervisor.finish_log_readers();

        let logs = supervisor.logs();
        assert_eq!(logs.len(), 2);
        assert!(logs.iter().any(|line| line.message == "bad"));
    }

    #[test]
    #[cfg(unix)]
    fn stop_sends_term_before_forced_kill() {
        let directory = TestDir::new("stop");
        let candidate = directory.0.join("-d");
        fs::write(&candidate, "mode: rule\n").unwrap();
        let script = directory.0.join("runner.sh");
        fs::write(
            &script,
            "#!/bin/sh\ntrap 'exit 0' TERM\nwhile true; do sleep 1; done\n",
        )
        .unwrap();
        let mut permissions = fs::metadata(&script).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o755);
        }
        fs::set_permissions(&script, permissions).unwrap();

        let mut settings = config(&directory.0);
        settings.binary = script;
        let mut supervisor = CoreSupervisor::new(settings, candidate).unwrap();
        supervisor.start().unwrap();
        supervisor.stop().unwrap();
        assert_eq!(supervisor.state(), &SupervisorState::Stopped);
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn start_rejects_occupied_mixed_port_before_spawning_core() {
        let directory = TestDir::new("prestart-port-conflict");
        let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupant.local_addr().unwrap().port();
        let candidate = directory.0.join("config.yaml");
        fs::write(
            &candidate,
            format!("mixed-port: {occupied_port}\nmode: rule\n"),
        )
        .unwrap();

        let mut supervisor = CoreSupervisor::new(config(&directory.0), candidate).unwrap();
        supervisor.set_error_language(crate::i18n::Lang::ZhCn);
        let err = supervisor.start().unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert!(
            err.message.contains(&occupied_port.to_string()),
            "{}",
            err.message
        );
        assert!(
            err.message.contains(&std::process::id().to_string()),
            "{}",
            err.message
        );
        assert_eq!(supervisor.state(), &SupervisorState::Stopped);
        assert!(supervisor.child.is_none());
        drop(occupant);
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    fn health_rejects_healthy_controller_when_mixed_port_is_owned_by_another_pid() {
        let directory = TestDir::new("health-port-conflict");
        let occupant = TcpListener::bind("127.0.0.1:0").unwrap();
        let occupied_port = occupant.local_addr().unwrap().port();
        let controller = TcpListener::bind("127.0.0.1:0").unwrap();
        let controller_addr = controller.local_addr().unwrap();

        let server = thread::spawn(move || {
            // Serve two `/version` probes: one with mismatched PID, one with matching PID.
            for _ in 0..2 {
                let (mut stream, _) = controller.accept().unwrap();
                let mut request = Vec::new();
                let mut chunk = [0_u8; 128];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let size = stream.read(&mut chunk).unwrap();
                    if size == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..size]);
                }
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 21\r\nConnection: close\r\n\r\n{\"version\":\"1.19.36\"}",
                    )
                    .unwrap();
            }
        });

        let candidate = directory.0.join("config.yaml");
        fs::write(
            &candidate,
            format!("mixed-port: {occupied_port}\nmode: rule\n"),
        )
        .unwrap();
        let mut settings = config(&directory.0);
        settings.controller = controller_addr;
        let mut supervisor = CoreSupervisor::new(settings, candidate).unwrap();
        let self_pid = std::process::id();
        let other_pid = if self_pid == u32::MAX {
            self_pid - 1
        } else {
            self_pid + 1
        };

        // Controller is healthy, and TCP connect to occupied_port would succeed,
        // yet another PID owns occupied_port -> health() MUST report Conflict.
        supervisor.state = SupervisorState::Running { pid: other_pid };
        let conflict = supervisor.health(Duration::from_secs(1)).unwrap_err();
        assert_eq!(conflict.code, ErrorCode::Conflict);
        assert!(
            conflict.message.contains(&occupied_port.to_string()),
            "{}",
            conflict.message
        );
        assert!(
            conflict.message.contains(&self_pid.to_string()),
            "{}",
            conflict.message
        );

        // When the supervised PID actually owns the listener -> health() passes.
        supervisor.state = SupervisorState::Running { pid: self_pid };
        let health = supervisor.health(Duration::from_secs(1)).unwrap();
        assert_eq!(health.version, "1.19.36");

        server.join().unwrap();
        drop(occupant);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_normal_mode_child_survives_short_lived_spawner_thread_exit() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TestDir::new("linux-pdeathsig-thread");
        let candidate = directory.0.join("config.yaml");
        fs::write(&candidate, "mode: rule\n").unwrap();
        let script = directory.0.join("stay-alive.sh");
        fs::write(&script, "#!/bin/sh\nwhile true; do sleep 1; done\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let mut settings = config(&directory.0);
        settings.binary = script;

        // Start from a short-lived worker thread and immediately join it:
        // PR_SET_PDEATHSIG must be anchored to the process-lifetime spawner thread,
        // NOT the exiting worker thread.
        let mut supervisor = thread::spawn(move || {
            let mut supervisor = CoreSupervisor::new(settings, candidate).unwrap();
            supervisor.start().unwrap();
            supervisor
        })
        .join()
        .unwrap();

        thread::sleep(Duration::from_millis(120));
        supervisor.poll(Instant::now()).unwrap();
        assert!(
            matches!(supervisor.state(), SupervisorState::Running { .. }),
            "child died prematurely after worker thread exited: {:?}",
            supervisor.state()
        );
        supervisor.stop().unwrap();
        assert_eq!(supervisor.state(), &SupervisorState::Stopped);
    }
}
