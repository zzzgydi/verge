//! Windows privileged helper service (`VergeHelper`).
//!
//! Security model:
//! - Both `verge-helper.exe` AND its pinned `verge-mihomo.exe` are verified by
//!   SHA-256 during elevated installation and copied into `%ProgramData%\Verge\helper`,
//!   which is ACL-locked to `SYSTEM` and `Administrators` (write) and `Authenticated Users` (RX).
//! - The service listens on `\\.\pipe\verge-helper-v2` with `PIPE_REJECT_REMOTE_CLIENTS`
//!   and an explicit SDDL granting `0x0012019b` (client read/write without pipe-create)
//!   strictly to the installing user SID.
//! - On `StartCore`, the service ALWAYS executes its own LocalSystem-protected
//!   `%ProgramData%\Verge\helper\verge-mihomo.exe` after re-verifying its SHA-256
//!   against the install-time `--core-sha256` digest, and restricts `working_dir` and
//!   `config_path` to canonical paths inside the install-time `--data-dir`.
//! - Managed Mihomo runs inside a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)
//!   bound to the client pipe lease.

use std::{
    ffi::OsStr,
    fs,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt as _,
        fs::MetadataExt as _,
        io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
        process::CommandExt as _,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use sha2::{Digest as _, Sha256};
use verge_helper_protocol::{
    HelperRequest, HelperResponse, MAX_REQUEST_BYTES, PROTOCOL_VERSION, WINDOWS_HELPER_PIPE_NAME,
    WINDOWS_HELPER_SERVICE_NAME, validate_frame_payload,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        ERROR_SERVICE_CANNOT_ACCEPT_CTRL, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE,
        ERROR_SHARING_VIOLATION, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    Security::{
        ACL,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
            SetNamedSecurityInfoW,
        },
        DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH, MoveFileExW, PIPE_ACCESS_DUPLEX,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
        },
        Services::{
            CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
            OpenServiceW, QueryServiceStatusEx, RegisterServiceCtrlHandlerExW, SC_HANDLE,
            SC_MANAGER_ALL_ACCESS, SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_SHUTDOWN,
            SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
            SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
            SERVICE_ERROR_NORMAL, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS,
            SERVICE_STATUS_HANDLE, SERVICE_STATUS_PROCESS, SERVICE_STOP_PENDING, SERVICE_STOPPED,
            SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
            StartServiceCtrlDispatcherW, StartServiceW,
        },
        Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    },
};

use crate::windows_validation::{
    HELPER_DIR_SDDL, build_pipe_sddl, normalize_sha256_hex, strip_windows_verbatim_prefix,
    validate_core_launch_paths, validate_windows_data_dir_arg, validate_windows_sid,
    windows_canonical_path_within,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const ERROR_SERVICE_MARKED_FOR_DELETE: i32 = 1072;
const DISPLAY_NAME: &str = "Verge Privileged Helper";
const MAX_CONCURRENT_PIPES: u32 = 8;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(5);
const SERVICE_STOP_TIMEOUT: Duration = Duration::from_secs(10);
const SERVICE_PROCESS_EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const SERVICE_POLL_INTERVAL: Duration = Duration::from_millis(100);
const FILE_REMOVE_TIMEOUT: Duration = Duration::from_secs(3);
const FILE_REMOVE_RETRY_INTERVAL: Duration = Duration::from_millis(50);

struct ServiceConfig {
    allowed_sid: String,
    core_sha256: String,
    allowed_data_dir: PathBuf,
}

static SERVICE_CONFIG: OnceLock<ServiceConfig> = OnceLock::new();
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static STATUS_HANDLE: Mutex<isize> = Mutex::new(0);

struct ManagedCore {
    child: Child,
    _job: OwnedHandle,
}

impl ManagedCore {
    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn run_cli() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--version") | Some("-V") | Some("version") => {
            if args.next().is_some() {
                return Err("unexpected argument for version".into());
            }
            println!("verge-helper {}", crate::HELPER_VERSION);
            Ok(())
        }
        Some("install") => run_install(args),
        Some("uninstall") => run_uninstall(),
        Some("service") => run_service(args),
        _ => Err(
            "usage: verge-helper <--version | install --source PATH --sha256 HEX --core-source PATH --core-sha256 HEX --sid SID --data-dir DIR | uninstall | service --sid SID --core-sha256 HEX --data-dir DIR>"
                .into(),
        ),
    }
}

fn wide_null(value: &str) -> Vec<u16> {
    OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn helper_install_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("Verge").join("helper")
}

pub fn install_target_path() -> PathBuf {
    helper_install_dir().join("verge-helper.exe")
}

pub fn installed_core_path() -> PathBuf {
    helper_install_dir().join("verge-mihomo.exe")
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

fn reject_symlink_or_reparse(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing symlink or reparse point at {}", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn display_clean_data_dir(dir: &Path) -> String {
    let resolved = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    strip_windows_verbatim_prefix(&resolved.to_string_lossy())
        .trim_end_matches(['\\', '/'])
        .to_owned()
}

fn read_verified_regular_file(path: &Path, expected_sha256: &str) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} must be a regular file, not a symlink", path.display()),
        ));
    }
    let bytes = fs::read(path)?;
    let actual = hex::encode(Sha256::digest(&bytes));
    if actual != expected_sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "SHA-256 mismatch for {}: expected {expected_sha256}, got {actual}",
                path.display()
            ),
        ));
    }
    Ok(bytes)
}

fn atomic_replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    let src = wide_null(&source.to_string_lossy());
    let dst = wide_null(&destination.to_string_lossy());
    let ok = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn harden_directory_acl(dir: &Path) -> io::Result<()> {
    // Reject symlinks/junctions immediately before replacing the directory ACL.
    reject_symlink_or_reparse(dir)?;
    let sddl_w = wide_null(HELPER_DIR_SDDL);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &raw mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || sd.is_null() {
        return Err(io::Error::last_os_error());
    }

    let result = (|| -> io::Result<()> {
        let mut owner: PSID = std::ptr::null_mut();
        let mut owner_defaulted: i32 = 0;
        if unsafe { GetSecurityDescriptorOwner(sd, &raw mut owner, &raw mut owner_defaulted) } == 0
            || owner.is_null()
        {
            return Err(io::Error::last_os_error());
        }

        let mut dacl_present: i32 = 0;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut dacl_defaulted: i32 = 0;
        if unsafe {
            GetSecurityDescriptorDacl(
                sd,
                &raw mut dacl_present,
                &raw mut dacl,
                &raw mut dacl_defaulted,
            )
        } == 0
            || dacl_present == 0
            || dacl.is_null()
        {
            return Err(io::Error::last_os_error());
        }

        let path_w = wide_null(&dir.to_string_lossy());
        let rc = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                std::ptr::null_mut(),
                dacl,
                std::ptr::null(),
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        Ok(())
    })();

    unsafe {
        LocalFree(sd);
    }
    result
}

fn write_staged_exclusive_file(dir: &Path, prefix: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    for attempt in 0..8u32 {
        let candidate = dir.join(format!(".{prefix}.{pid}.{stamp}.{attempt}.tmp"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&candidate);
                    return Err(err);
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("unable to allocate exclusive staging file for {prefix}"),
    ))
}

fn run_install(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut source: Option<PathBuf> = None;
    let mut expected_sha256: Option<String> = None;
    let mut core_source: Option<PathBuf> = None;
    let mut core_sha256: Option<String> = None;
    let mut allowed_sid: Option<String> = None;
    let mut data_dir: Option<PathBuf> = None;

    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--source" => source = Some(PathBuf::from(args.next().ok_or("missing --source")?)),
            "--sha256" => expected_sha256 = Some(args.next().ok_or("missing --sha256")?),
            "--core-source" => {
                core_source = Some(PathBuf::from(args.next().ok_or("missing --core-source")?))
            }
            "--core-sha256" => core_sha256 = Some(args.next().ok_or("missing --core-sha256")?),
            "--sid" => allowed_sid = Some(args.next().ok_or("missing --sid")?),
            "--data-dir" => {
                data_dir = Some(PathBuf::from(args.next().ok_or("missing --data-dir")?))
            }
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }

    let source = source.ok_or("missing --source")?;
    let expected = normalize_sha256_hex(&expected_sha256.ok_or("missing --sha256")?)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let core_source = core_source.ok_or("missing --core-source")?;
    let core_expected = normalize_sha256_hex(&core_sha256.ok_or("missing --core-sha256")?)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let sid = allowed_sid.ok_or("missing --sid")?;
    validate_windows_sid(&sid).map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let data_dir_raw = data_dir.ok_or("missing --data-dir")?;
    let validated_data_dir = validate_windows_data_dir_arg(&data_dir_raw.to_string_lossy())
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let data_dir_path = PathBuf::from(&validated_data_dir);
    reject_symlink_or_reparse(&data_dir_path)?;
    let data_dir = PathBuf::from(display_clean_data_dir(&data_dir_path));

    let helper_bytes = read_verified_regular_file(&source, &expected)?;
    let core_bytes = read_verified_regular_file(&core_source, &core_expected)?;

    let target_dir = helper_install_dir();
    if let Some(parent) = target_dir.parent() {
        reject_symlink_or_reparse(parent)?;
        fs::create_dir_all(parent)?;
        reject_symlink_or_reparse(parent)?;
        harden_directory_acl(parent)?;
    }
    reject_symlink_or_reparse(&target_dir)?;
    fs::create_dir_all(&target_dir)?;
    reject_symlink_or_reparse(&target_dir)?;
    harden_directory_acl(&target_dir)?;

    stop_and_delete_service()?;

    let helper_target = install_target_path();
    let core_target = installed_core_path();
    reject_symlink_or_reparse(&helper_target)?;
    reject_symlink_or_reparse(&core_target)?;

    let helper_tmp = write_staged_exclusive_file(&target_dir, "verge-helper", &helper_bytes)?;
    let core_tmp = match write_staged_exclusive_file(&target_dir, "verge-mihomo", &core_bytes) {
        Ok(path) => path,
        Err(err) => {
            let _ = fs::remove_file(&helper_tmp);
            return Err(err.into());
        }
    };

    if let Err(err) = atomic_replace_file(&helper_tmp, &helper_target) {
        let _ = fs::remove_file(&helper_tmp);
        let _ = fs::remove_file(&core_tmp);
        return Err(err.into());
    }
    if let Err(err) = atomic_replace_file(&core_tmp, &core_target) {
        let _ = fs::remove_file(&core_tmp);
        return Err(err.into());
    }

    let cmdline = format!(
        "\"{}\" service --sid {} --core-sha256 {} --data-dir \"{}\"",
        helper_target.display(),
        sid,
        core_expected,
        data_dir.display(),
    );

    if let Err(err) = create_and_start_service(&cmdline) {
        let _ = stop_and_delete_service();
        return Err(err.into());
    }
    Ok(())
}

fn remove_installed_file(path: &Path, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err)
                if matches!(err.raw_os_error(), Some(code)
                if code == ERROR_ACCESS_DENIED as i32 || code == ERROR_SHARING_VIOLATION as i32)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(FILE_REMOVE_RETRY_INTERVAL)
            }
            Err(err) => {
                return Err(io::Error::new(
                    err.kind(),
                    format!("failed to remove {}: {err}", path.display()),
                ));
            }
        }
    }
}

fn run_uninstall() -> Result<(), Box<dyn std::error::Error>> {
    stop_and_delete_service()?;
    let core = remove_installed_file(&installed_core_path(), FILE_REMOVE_TIMEOUT);
    let helper = remove_installed_file(&install_target_path(), FILE_REMOVE_TIMEOUT);
    core.and(helper)?;
    Ok(())
}

fn create_and_start_service(cmdline: &str) -> io::Result<()> {
    let svc_name = wide_null(WINDOWS_HELPER_SERVICE_NAME);
    let display = wide_null(DISPLAY_NAME);
    let bin_path = wide_null(cmdline);
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut service = std::ptr::null_mut();
        let mut last_err = None;
        for _ in 0..30 {
            service = CreateServiceW(
                scm,
                svc_name.as_ptr(),
                display.as_ptr(),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                bin_path.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            );
            if !service.is_null() {
                last_err = None;
                break;
            }
            let err = io::Error::last_os_error();
            let marked_for_delete = err.raw_os_error() == Some(ERROR_SERVICE_MARKED_FOR_DELETE);
            last_err = Some(err);
            if !marked_for_delete {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if service.is_null() {
            CloseServiceHandle(scm);
            return Err(last_err.unwrap_or_else(io::Error::last_os_error));
        }
        let started = StartServiceW(service, 0, std::ptr::null());
        let start_err = if started == 0 {
            Some(io::Error::last_os_error())
        } else {
            None
        };
        CloseServiceHandle(service);
        CloseServiceHandle(scm);
        if let Some(err) = start_err {
            return Err(err);
        }
    }
    Ok(())
}

fn query_service_status_process(service: SC_HANDLE) -> io::Result<SERVICE_STATUS_PROCESS> {
    let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut needed: u32 = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            service,
            SC_STATUS_PROCESS_INFO,
            (&raw mut status).cast::<u8>(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &raw mut needed,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(status)
    }
}

fn open_service_process_for_wait(pid: u32) -> Option<OwnedHandle> {
    if pid == 0 {
        return None;
    }
    let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is a newly opened valid process handle owned by us.
    Some(unsafe { OwnedHandle::from_raw_handle(raw as _) })
}

fn wait_for_process_exit(process: &OwnedHandle, timeout: Duration) -> io::Result<()> {
    let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    let waited = unsafe { WaitForSingleObject(process.as_raw_handle() as HANDLE, timeout_ms) };
    if waited == WAIT_OBJECT_0 {
        Ok(())
    } else if waited == WAIT_TIMEOUT {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "{WINDOWS_HELPER_SERVICE_NAME} service process did not exit within {}ms",
                timeout.as_millis()
            ),
        ))
    } else {
        Err(io::Error::last_os_error())
    }
}

fn stop_and_delete_service() -> io::Result<()> {
    let svc_name = wide_null(WINDOWS_HELPER_SERVICE_NAME);
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return Err(io::Error::last_os_error());
        }
        let service = OpenServiceW(scm, svc_name.as_ptr(), SERVICE_ALL_ACCESS);
        if service.is_null() {
            let err = io::Error::last_os_error();
            CloseServiceHandle(scm);
            if err.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) {
                return Ok(());
            }
            return Err(err);
        }

        let result = (|| -> io::Result<()> {
            let deadline = Instant::now() + SERVICE_STOP_TIMEOUT;
            let mut service_process = None;
            let mut stop_sent = false;
            loop {
                let status = query_service_status_process(service)?;
                if status.dwCurrentState == SERVICE_STOPPED {
                    break;
                }
                if status.dwCurrentState == SERVICE_RUNNING && !stop_sent {
                    service_process = open_service_process_for_wait(status.dwProcessId);
                    let mut control_status: SERVICE_STATUS = std::mem::zeroed();
                    if ControlService(service, SERVICE_CONTROL_STOP, &raw mut control_status) != 0 {
                        stop_sent = true;
                    } else {
                        let err = io::Error::last_os_error();
                        if !matches!(err.raw_os_error(), Some(code) if code == ERROR_SERVICE_NOT_ACTIVE as i32
                            || code == ERROR_SERVICE_CANNOT_ACCEPT_CTRL as i32)
                        {
                            return Err(err);
                        }
                    }
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("timed out waiting for {WINDOWS_HELPER_SERVICE_NAME} to stop"),
                    ));
                }
                std::thread::sleep(SERVICE_POLL_INTERVAL);
            }
            if let Some(process) = service_process.as_ref() {
                wait_for_process_exit(process, SERVICE_PROCESS_EXIT_TIMEOUT)?;
            }

            if DeleteService(service) == 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(ERROR_SERVICE_MARKED_FOR_DELETE) {
                    return Err(err);
                }
            }
            Ok(())
        })();

        CloseServiceHandle(service);
        CloseServiceHandle(scm);
        result
    }
}

fn run_service(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut allowed_sid: Option<String> = None;
    let mut core_sha256: Option<String> = None;
    let mut data_dir: Option<PathBuf> = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--sid" => allowed_sid = Some(args.next().ok_or("missing --sid")?),
            "--core-sha256" => core_sha256 = Some(args.next().ok_or("missing --core-sha256")?),
            "--data-dir" => {
                data_dir = Some(PathBuf::from(args.next().ok_or("missing --data-dir")?))
            }
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }
    let sid = allowed_sid.ok_or("missing --sid")?;
    validate_windows_sid(&sid).map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let core_sha256 = normalize_sha256_hex(&core_sha256.ok_or("missing --core-sha256")?)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let allowed_data_dir_raw = data_dir.ok_or("missing --data-dir")?;
    let allowed_data_dir = PathBuf::from(
        validate_windows_data_dir_arg(&allowed_data_dir_raw.to_string_lossy())
            .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?,
    );
    let _ = SERVICE_CONFIG.set(ServiceConfig {
        allowed_sid: sid,
        core_sha256,
        allowed_data_dir,
    });

    let mut svc_name = wide_null(WINDOWS_HELPER_SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: svc_name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            STOP_REQUESTED.store(true, Ordering::SeqCst);
            report_service_status(SERVICE_STOP_PENDING, 0);
            let _ = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(WINDOWS_HELPER_PIPE_NAME);
            0
        }
        SERVICE_CONTROL_INTERROGATE => 0,
        _ => 120,
    }
}

fn report_service_status(state: u32, exit_code: u32) {
    let raw = *STATUS_HANDLE.lock().unwrap();
    if raw == 0 {
        return;
    }
    let handle = raw as SERVICE_STATUS_HANDLE;
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_RUNNING || state == SERVICE_STOPPED {
            0
        } else {
            3_000
        },
    };
    unsafe {
        let _ = SetServiceStatus(handle, &raw const status);
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut windows_sys::core::PWSTR) {
    let svc_name = wide_null(WINDOWS_HELPER_SERVICE_NAME);
    let handle = unsafe {
        RegisterServiceCtrlHandlerExW(
            svc_name.as_ptr(),
            Some(service_ctrl_handler),
            std::ptr::null(),
        )
    };
    if handle.is_null() {
        return;
    }
    *STATUS_HANDLE.lock().unwrap() = handle as isize;
    report_service_status(SERVICE_START_PENDING, 0);

    let active_core: Arc<Mutex<Option<ManagedCore>>> = Arc::new(Mutex::new(None));
    let config = SERVICE_CONFIG
        .get()
        .expect("service config initialized before dispatcher");

    report_service_status(SERVICE_RUNNING, 0);
    let exit_code = match serve_named_pipe_loop(config, &active_core) {
        Ok(()) => 0,
        Err(_) => 1,
    };

    if let Some(core) = active_core.lock().unwrap().take() {
        core.stop();
    }
    report_service_status(SERVICE_STOPPED, exit_code);
}

fn create_secured_pipe_instance(sddl: &str, first: bool) -> io::Result<OwnedHandle> {
    let pipe_name = wide_null(WINDOWS_HELPER_PIPE_NAME);
    let sddl_wide = wide_null(sddl);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &raw mut sd,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 {
        return Err(io::Error::last_os_error());
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let raw = unsafe {
        CreateNamedPipeW(
            pipe_name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            MAX_CONCURRENT_PIPES,
            16 * 1024,
            16 * 1024,
            0,
            &raw const sa,
        )
    };
    unsafe {
        LocalFree(sd);
    }
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a newly created valid Windows kernel handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw as _) })
}

fn serve_named_pipe_loop(
    config: &ServiceConfig,
    active_core: &Arc<Mutex<Option<ManagedCore>>>,
) -> io::Result<()> {
    let sddl = build_pipe_sddl(&config.allowed_sid)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let mut first = true;
    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        let pipe = match create_secured_pipe_instance(&sddl, first) {
            Ok(pipe) => {
                first = false;
                pipe
            }
            Err(err)
                if !first
                    && matches!(
                        err.raw_os_error(),
                        Some(code)
                            if code == ERROR_PIPE_BUSY as i32 || code == ERROR_ACCESS_DENIED as i32
                    ) =>
            {
                // All concurrent pipe instances are currently occupied; back off
                // instead of terminating the service and killing any active TUN core.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(err) => return Err(err),
        };
        let connected =
            unsafe { ConnectNamedPipe(pipe.as_raw_handle() as HANDLE, std::ptr::null_mut()) };
        if connected == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
                continue;
            }
        }
        if STOP_REQUESTED.load(Ordering::SeqCst) {
            break;
        }
        let core_sha256 = config.core_sha256.clone();
        let data_dir = config.allowed_data_dir.clone();
        let core_slot = Arc::clone(active_core);
        let _ = std::thread::Builder::new()
            .name("verge-helper-pipe".into())
            .spawn(move || {
                handle_pipe_client(pipe, &core_sha256, &data_dir, &core_slot);
            });
    }
    Ok(())
}

fn read_frame_with_deadline(
    file: &mut fs::File,
    deadline: Instant,
) -> Result<Vec<u8>, &'static str> {
    let handle = file.as_raw_handle() as HANDLE;
    let mut frame = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if Instant::now() >= deadline {
            return Err("request read timed out");
        }
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err("client pipe closed");
        }
        if avail == 0 {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        match file.read(&mut byte) {
            Ok(0) => return Err("client pipe closed"),
            Ok(_) => {
                frame.push(byte[0]);
                if frame.len() as u64 > MAX_REQUEST_BYTES {
                    return Err("request frame exceeds maximum allowed size");
                }
                if byte[0] == b'\n' {
                    return Ok(frame);
                }
            }
            Err(_) => return Err("pipe read error"),
        }
    }
}

fn handle_pipe_client(
    pipe: OwnedHandle,
    core_sha256: &str,
    allowed_data_dir: &Path,
    active_core: &Arc<Mutex<Option<ManagedCore>>>,
) {
    let mut file = fs::File::from(pipe);
    let frame = match read_frame_with_deadline(&mut file, Instant::now() + REQUEST_READ_TIMEOUT) {
        Ok(frame) => frame,
        Err(message) => {
            let _ = write_pipe_response(
                &mut file,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: message.into(),
                },
            );
            finish_pipe(&file);
            return;
        }
    };

    let payload = match validate_frame_payload(&frame) {
        Ok(payload) => payload,
        Err(error) => {
            let _ = write_pipe_response(
                &mut file,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                },
            );
            finish_pipe(&file);
            return;
        }
    };

    let request: HelperRequest = match serde_json::from_str(payload) {
        Ok(req) => req,
        Err(error) => {
            let _ = write_pipe_response(
                &mut file,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                },
            );
            finish_pipe(&file);
            return;
        }
    };

    match request {
        HelperRequest::Ping { protocol_version } => {
            let response = if protocol_version == PROTOCOL_VERSION {
                HelperResponse::Pong {
                    protocol_version: PROTOCOL_VERSION,
                }
            } else {
                HelperResponse::Error {
                    code: "protocol_mismatch".into(),
                    message: format!(
                        "unsupported protocol version {protocol_version} (expected {PROTOCOL_VERSION})"
                    ),
                }
            };
            let _ = write_pipe_response(&mut file, &response);
        }
        HelperRequest::GetCapabilities => {
            let _ = write_pipe_response(
                &mut file,
                &HelperResponse::Capabilities {
                    protocol_version: PROTOCOL_VERSION,
                    helper_version: Some(crate::HELPER_VERSION.to_owned()),
                    tun_lifecycle: false,
                    tun_fd_lease: false,
                    system_proxy: false,
                    managed_core_tun: true,
                    managed_core_sha256: Some(core_sha256.to_owned()),
                    managed_data_dir: Some(display_clean_data_dir(allowed_data_dir)),
                },
            );
        }
        HelperRequest::StartCore {
            binary,
            working_dir,
            config_path,
        } => {
            // Stop any existing elevated core BEFORE launching the replacement so
            // the two instances never race on controller ports or cache files.
            if let Some(previous) = active_core.lock().unwrap().take() {
                previous.stop();
            }
            match start_managed_core(
                &binary,
                &working_dir,
                &config_path,
                core_sha256,
                allowed_data_dir,
            ) {
                Ok(core) => {
                    let pid = core.child.id();
                    *active_core.lock().unwrap() = Some(core);
                    if write_pipe_response(&mut file, &HelperResponse::CoreStarted { pid }).is_ok()
                    {
                        wait_for_lease_end(&file, active_core, pid);
                    }
                    let mut guard = active_core.lock().unwrap();
                    if guard.as_ref().is_some_and(|c| c.child.id() == pid)
                        && let Some(core) = guard.take()
                    {
                        core.stop();
                    }
                    let _ = write_pipe_response(&mut file, &HelperResponse::CoreStopped);
                }
                Err(message) => {
                    let _ = write_pipe_response(
                        &mut file,
                        &HelperResponse::Error {
                            code: "start_core_failed".into(),
                            message,
                        },
                    );
                }
            }
        }
        HelperRequest::StopCore => {
            if let Some(core) = active_core.lock().unwrap().take() {
                core.stop();
            }
            let _ = write_pipe_response(&mut file, &HelperResponse::CoreStopped);
        }
        _ => {
            let _ = write_pipe_response(
                &mut file,
                &HelperResponse::Error {
                    code: "unsupported".into(),
                    message: "operation is not supported by the Windows helper".into(),
                },
            );
        }
    }

    finish_pipe(&file);
}

fn finish_pipe(file: &fs::File) {
    let handle = file.as_raw_handle() as HANDLE;
    // Ensure client reads the full response buffer before tearing down the pipe.
    unsafe {
        let _ = FlushFileBuffers(handle);
        let _ = DisconnectNamedPipe(handle);
    }
}

fn wait_for_lease_end(file: &fs::File, active_core: &Arc<Mutex<Option<ManagedCore>>>, pid: u32) {
    let handle = file.as_raw_handle() as HANDLE;
    while !STOP_REQUESTED.load(Ordering::SeqCst) {
        let mut avail: u32 = 0;
        let ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &raw mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) || err.raw_os_error().is_some()
            {
                break;
            }
        }
        if avail > 0 {
            break;
        }
        let exited = {
            let mut guard = active_core.lock().unwrap();
            match guard.as_mut() {
                Some(core) if core.child.id() == pid => {
                    matches!(core.child.try_wait(), Ok(Some(_)) | Err(_))
                }
                _ => true,
            }
        };
        if exited {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn authorize_core_launch_paths(
    binary: &str,
    working_dir: &str,
    config_path: &str,
    allowed_data_dir: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    validate_core_launch_paths(binary, working_dir, config_path).map_err(str::to_owned)?;
    let _ = validate_windows_data_dir_arg(&allowed_data_dir.to_string_lossy())
        .map_err(str::to_owned)?;
    let work_path = Path::new(working_dir);
    let cfg_path = Path::new(config_path);

    if !work_path.is_absolute() || !cfg_path.is_absolute() {
        return Err("core launch paths must be absolute".into());
    }

    // Confine working_dir and config_path strictly inside the install-time data directory.
    let data_meta = fs::symlink_metadata(allowed_data_dir)
        .map_err(|e| format!("cannot inspect allowed data directory: {e}"))?;
    if is_reparse_or_symlink(&data_meta) || !data_meta.file_type().is_dir() {
        return Err(
            "authorized Verge data directory must be a real directory, not a symlink".into(),
        );
    }
    let canonical_data = fs::canonicalize(allowed_data_dir)
        .map_err(|e| format!("cannot resolve allowed data directory: {e}"))?;
    let canonical_data_str = canonical_data.to_string_lossy();

    let work_meta =
        fs::symlink_metadata(work_path).map_err(|e| format!("cannot inspect working dir: {e}"))?;
    if is_reparse_or_symlink(&work_meta) || !work_meta.file_type().is_dir() {
        return Err("core working dir must be a real directory, not a symlink".into());
    }
    let canonical_work =
        fs::canonicalize(work_path).map_err(|e| format!("cannot resolve working dir: {e}"))?;
    let canonical_work_str = canonical_work.to_string_lossy();
    if !windows_canonical_path_within(&canonical_work_str, &canonical_data_str) {
        return Err("core working dir is outside the authorized Verge data directory".into());
    }

    let cfg_meta =
        fs::symlink_metadata(cfg_path).map_err(|e| format!("cannot inspect config: {e}"))?;
    if is_reparse_or_symlink(&cfg_meta) || !cfg_meta.file_type().is_file() {
        return Err("core config must be a regular file, not a symlink".into());
    }
    let canonical_cfg =
        fs::canonicalize(cfg_path).map_err(|e| format!("cannot resolve config path: {e}"))?;
    let canonical_cfg_str = canonical_cfg.to_string_lossy();
    if !windows_canonical_path_within(&canonical_cfg_str, &canonical_data_str) {
        return Err("core config is outside the authorized Verge data directory".into());
    }

    Ok((
        PathBuf::from(strip_windows_verbatim_prefix(&canonical_work_str)),
        PathBuf::from(strip_windows_verbatim_prefix(&canonical_cfg_str)),
    ))
}

fn start_managed_core(
    binary: &str,
    working_dir: &str,
    config_path: &str,
    core_sha256: &str,
    allowed_data_dir: &Path,
) -> Result<ManagedCore, String> {
    let (work_path, cfg_path) =
        authorize_core_launch_paths(binary, working_dir, config_path, allowed_data_dir)?;

    // Re-verify the LocalSystem-protected binary installed in %ProgramData%\Verge\helper.
    let trusted_core = installed_core_path();
    read_verified_regular_file(&trusted_core, core_sha256)
        .map_err(|e| format!("trusted core verification failed: {e}"))?;

    let job_raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job_raw.is_null() {
        return Err(format!(
            "CreateJobObjectW failed: {}",
            io::Error::last_os_error()
        ));
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let configured = unsafe {
        SetInformationJobObject(
            job_raw,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if configured == 0 {
        let err = io::Error::last_os_error();
        unsafe { CloseHandle(job_raw) };
        return Err(format!("SetInformationJobObject failed: {err}"));
    }
    // SAFETY: `job_raw` is a newly created valid job handle.
    let job = unsafe { OwnedHandle::from_raw_handle(job_raw as _) };

    let mut child = Command::new(&trusted_core)
        .arg("-d")
        .arg(&work_path)
        .arg("-f")
        .arg(&cfg_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("failed to spawn elevated Mihomo core: {e}"))?;

    let assigned = unsafe {
        AssignProcessToJobObject(
            job.as_raw_handle() as HANDLE,
            child.as_raw_handle() as HANDLE,
        )
    };
    if assigned == 0 {
        let err = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("AssignProcessToJobObject failed: {err}"));
    }

    Ok(ManagedCore { child, _job: job })
}

fn write_pipe_response(file: &mut fs::File, response: &HelperResponse) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(response).map_err(io::Error::other)?;
    bytes.push(b'\n');
    file.write_all(&bytes)?;
    let _ = unsafe { FlushFileBuffers(file.as_raw_handle() as HANDLE) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempTree(PathBuf);

    impl TempTree {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "verge-helper-auth-{label}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn authorize_core_launch_paths_accepts_children_and_strips_verbatim_prefix() {
        let root = TempTree::new("ok");
        let data_dir = root.0.join("Verge");
        let runtime_dir = data_dir.join("runtime");
        let work_dir = runtime_dir.join("mihomo");
        fs::create_dir_all(&work_dir).unwrap();
        let cfg = runtime_dir.join("runtime-config.yaml");
        fs::write(&cfg, b"mode: rule\n").unwrap();

        let (resolved_work, resolved_cfg) = authorize_core_launch_paths(
            r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
            &work_dir.to_string_lossy(),
            &format!("{}/runtime-config.yaml", runtime_dir.display()),
            &data_dir,
        )
        .unwrap();
        let canonical_data = fs::canonicalize(&data_dir).unwrap();
        let expected_work = PathBuf::from(strip_windows_verbatim_prefix(
            &fs::canonicalize(&work_dir).unwrap().to_string_lossy(),
        ));
        let expected_cfg = PathBuf::from(strip_windows_verbatim_prefix(
            &fs::canonicalize(&cfg).unwrap().to_string_lossy(),
        ));
        assert!(!resolved_work.to_string_lossy().starts_with(r"\\?\"));
        assert!(!resolved_cfg.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(resolved_work, expected_work);
        assert_eq!(resolved_cfg, expected_cfg);
        assert!(windows_canonical_path_within(
            &resolved_work.to_string_lossy(),
            &canonical_data.to_string_lossy()
        ));
        assert!(windows_canonical_path_within(
            &resolved_cfg.to_string_lossy(),
            &canonical_data.to_string_lossy()
        ));

        // Service install stores a canonicalized --data-dir, while callers may still
        // pass uncanonicalized paths (e.g. Windows 8.3 short names like RUNNER~1).
        let clean_data_dir = PathBuf::from(display_clean_data_dir(&data_dir));
        let (resolved_work_clean, resolved_cfg_clean) = authorize_core_launch_paths(
            r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
            &work_dir.to_string_lossy(),
            &format!("{}/runtime-config.yaml", runtime_dir.display()),
            &clean_data_dir,
        )
        .unwrap();
        assert_eq!(resolved_work_clean, expected_work);
        assert_eq!(resolved_cfg_clean, expected_cfg);
    }

    #[test]
    fn authorize_core_launch_paths_rejects_out_of_bounds_sibling_and_junction_escapes() {
        let root = TempTree::new("reject");
        let data_dir = root.0.join("Verge");
        let sibling_dir = root.0.join("Verge2");
        let outside_dir = root.0.join("Outside");
        let runtime_dir = data_dir.join("runtime");
        let work_dir = runtime_dir.join("mihomo");
        let sibling_work_dir = sibling_dir.join("runtime").join("mihomo");
        fs::create_dir_all(&work_dir).unwrap();
        fs::create_dir_all(&sibling_work_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        let valid_cfg = runtime_dir.join("runtime-config.yaml");
        let outside_cfg = outside_dir.join("evil.yaml");
        fs::write(&valid_cfg, b"mode: rule\n").unwrap();
        fs::write(&outside_cfg, b"mode: rule\n").unwrap();

        // Sibling prefix collision (`Verge2` vs `Verge`) must be rejected.
        let err = authorize_core_launch_paths(
            r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
            &sibling_work_dir.to_string_lossy(),
            &valid_cfg.to_string_lossy(),
            &data_dir,
        )
        .unwrap_err();
        assert!(
            err.contains("outside the authorized Verge data directory"),
            "got {err}"
        );

        // Config outside authorized data dir must be rejected.
        let err = authorize_core_launch_paths(
            r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
            &work_dir.to_string_lossy(),
            &outside_cfg.to_string_lossy(),
            &data_dir,
        )
        .unwrap_err();
        assert!(
            err.contains("outside the authorized Verge data directory"),
            "got {err}"
        );

        // Directory junction inside authorized data dir pointing outside must be rejected.
        let junction = runtime_dir.join("mihomo-junction");
        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction.to_string_lossy(),
                &outside_dir.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
        let err = authorize_core_launch_paths(
            r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
            &junction.to_string_lossy(),
            &valid_cfg.to_string_lossy(),
            &data_dir,
        )
        .unwrap_err();
        let _ = fs::remove_dir(&junction);
        assert!(
            err.contains("not a symlink") || err.contains("outside the authorized"),
            "expected junction rejection, got {err}"
        );
    }

    #[test]
    fn uninstall_reports_file_locks_and_tolerates_missing_files() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = TempTree::new("cleanup-retry");
        let helper = root.0.join("verge-helper.exe");
        fs::write(&helper, b"helper").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&helper)
            .unwrap();
        assert!(remove_installed_file(&helper, Duration::ZERO).is_err());
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            drop(locked);
        });
        remove_installed_file(&helper, FILE_REMOVE_TIMEOUT).unwrap();
        releaser.join().unwrap();
        assert!(!helper.exists());
        remove_installed_file(&helper, Duration::ZERO).unwrap();
    }
}
