//! User-owned releases. Only the signed downloader may call prepare. The worker
//! never accepts a destination, executable or package-manager command line.
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{self, Command},
    sync::OnceLock,
};

use crate::domain::{AppError, ErrorCode};
use sha2::{Digest, Sha256};

mod archive;
#[cfg(unix)]
mod linux;
mod transaction;

pub use transaction::{confirm_startup, watch_trial_shutdown};

// Order is significant. Replace the stable launcher last. No path in an
// archive or a recovery journal ever becomes a filesystem destination.
#[cfg(windows)]
const FILES: &[&str] = &[
    "sidecar/verge-mihomo.exe",
    "sidecar/manifest.json",
    "bin/verge-tapd.exe",
    "helper/verge-helper.exe",
    "helper/verge-helper.sha256",
    "verge-gpui.exe",
];
#[cfg(unix)]
const FILES: &[&str] = &[
    "sidecar/verge-mihomo",
    "sidecar/manifest.json",
    "bin/verge-tapd",
    "helper/verge-helper",
    "helper/verge-helper.sha256",
    "verge-gpui",
];
const MAIN: &str = FILES[FILES.len() - 1];
const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Bundle,
    #[cfg(unix)]
    Image,
    #[cfg(unix)]
    System(&'static str),
    /// Installed in the Nix store, which only a rebuild may change.
    #[cfg(unix)]
    Nix,
}

struct Location {
    entry: PathBuf,
    format: Format,
}

static LOCATION: OnceLock<Location> = OnceLock::new();
static LIFETIME: OnceLock<File> = OnceLock::new();

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn app_error(error: io::Error) -> AppError {
    let code = match error.kind() {
        io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        io::ErrorKind::InvalidData => ErrorCode::ValidationFailed,
        io::ErrorKind::AlreadyExists => ErrorCode::Conflict,
        _ => ErrorCode::PlatformFailed,
    };
    AppError::new(code, format!("Verge update: {error}"))
}

fn user_only() -> io::Result<()> {
    #[cfg(windows)]
    let privileged = unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 };
    #[cfg(unix)]
    let privileged = unsafe { libc::geteuid() == 0 || libc::getuid() != libc::geteuid() };
    if privileged || crate::identity::AppChannel::current().is_dev() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "run the installed release as a regular user",
        ));
    }
    Ok(())
}

fn checked(path: &Path, directory: bool) -> io::Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid("unexpected reparse point"));
        }
    }
    if !(if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    }) {
        return Err(invalid(
            "expected a regular file or directory, without links",
        ));
    }
    Ok(meta)
}

fn managed(root: &Path, name: &str) -> io::Result<PathBuf> {
    checked(root, true)?;
    let path = root.join(name);
    if let Some(parent) = path.parent().filter(|p| *p != root) {
        checked(parent, true)?;
    }
    checked(&path, false)?;
    Ok(path)
}

fn digest(mut input: impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut bytes = [0; 65536];
    loop {
        let size = input.read(&mut bytes)?;
        if size == 0 {
            break;
        }
        hash.update(&bytes[..size]);
    }
    Ok(hex::encode(hash.finalize()))
}

fn hash_file(path: &Path) -> io::Result<String> {
    if checked(path, false)?.len() > MAX_BYTES {
        return Err(invalid("file exceeds the update size limit"));
    }
    digest(File::open(path)?)
}

fn write_new(path: &Path, mut source: impl Read, len: u64, executable: bool) -> io::Result<()> {
    if len == 0 || len > MAX_BYTES {
        return Err(invalid("invalid release file size"));
    }
    let mut file = File::create_new(path)?;
    let result = (|| {
        if io::copy(&mut (&mut source).take(len + 1), &mut file)? != len {
            return Err(invalid("release file size mismatch"));
        }
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(windows)]
        let _ = executable;
        file.sync_all()
    })();
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    result
}

fn copy_new(from: &Path, to: &Path, executable: bool) -> io::Result<()> {
    let size = checked(from, false)?.len();
    write_new(to, File::open(from)?, size, executable)
}

fn is_binary(name: &str) -> bool {
    !name.ends_with(".json") && !name.ends_with(".sha256")
}

fn location() -> io::Result<&'static Location> {
    if let Some(loc) = LOCATION.get() {
        return Ok(loc);
    }
    let entry = env::current_exe()?;
    #[cfg(unix)]
    let loc = linux::locate(entry)?;
    #[cfg(windows)]
    let loc = Location {
        entry,
        format: Format::Bundle,
    };
    let _ = LOCATION.set(loc);
    Ok(LOCATION.get().unwrap())
}

impl Location {
    fn root(&self) -> &Path {
        self.entry.parent().unwrap()
    }

    fn asset(&self) -> io::Result<String> {
        let arch = match env::consts::ARCH {
            "x86_64" => "x86_64",
            "aarch64" => "arm64",
            _ => return Err(invalid("unsupported release architecture")),
        };
        #[cfg(windows)]
        let (os, ext) = ("windows", "zip");
        #[cfg(unix)]
        let (os, ext) = (
            "linux",
            match self.format {
                Format::Bundle => "tar.gz",
                Format::Image => "AppImage",
                Format::System(ext) => ext,
                Format::Nix => {
                    return Err(invalid(
                        "Nix manages this installation. Update the flake input and rebuild.",
                    ));
                }
            },
        );
        Ok(format!("Verge-{os}-{arch}.{ext}"))
    }

    fn validate(&self) -> io::Result<()> {
        user_only()?;
        checked(self.root(), true)?;
        checked(&self.entry, false)?;
        if self.format == Format::Bundle && self.entry.file_name() != Some(MAIN.as_ref()) {
            return Err(invalid("run the original Verge launcher to update"));
        }
        #[cfg(unix)]
        linux::owned_directory(self.root())?;
        Ok(())
    }
}

pub fn asset_name() -> Result<String, AppError> {
    location().and_then(Location::asset).map_err(app_error)
}

/// Installed by a package manager: the program directory is read-only to this
/// user, so there is no portable update to recover and no file lock to hold.
pub fn is_system_package() -> bool {
    #[cfg(unix)]
    return location().is_ok_and(|loc| matches!(loc.format, Format::System(_) | Format::Nix));
    #[cfg(windows)]
    false
}

#[cfg(unix)]
pub fn is_nix_managed() -> bool {
    location().is_ok_and(|loc| loc.format == Format::Nix)
}

pub fn restart_path() -> Result<PathBuf, AppError> {
    location().map(|loc| loc.entry.clone()).map_err(app_error)
}

/// The executable a login entry may keep referring to across upgrades. A Nix
/// store path goes away after an upgrade and garbage collection.
#[cfg(unix)]
pub fn login_path() -> Result<PathBuf, AppError> {
    if !is_nix_managed() {
        return restart_path();
    }
    let paths = env::var_os("PATH").unwrap_or_default();
    linux::profile_launcher(&paths, Path::new("/nix/store"))
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))
}

/// The original daemon must release its IPC endpoint and instance lock first.
/// A native package remains under package-manager control even if launch fails.
pub fn relaunch_system_package(version: &str) -> Result<(), AppError> {
    #[cfg(unix)]
    if is_system_package() {
        return linux::relaunch_package(&restart_path()?, version).map_err(|error| {
            AppError::new(ErrorCode::PlatformFailed, format!(
                "Package installed, but Verge {version} did not confirm startup ({error}). Use the system package manager to reinstall or roll back Verge."
            ))
        });
    }
    #[cfg(windows)]
    let _ = version;
    Err(app_error(invalid("not a native Linux package")))
}

pub fn prepare(archive: &Path, sha256: &str, version: &str) -> Result<(), AppError> {
    (|| {
        user_only()?;
        let loc = location()?;
        #[cfg(unix)]
        if matches!(loc.format, Format::System(_)) {
            return linux::package_install(loc, archive, sha256);
        }
        loc.validate()?;
        transaction::prepare(loc, archive, sha256, version)
    })()
    .map_err(app_error)
}

#[cfg(unix)]
pub fn can_install_for_user() -> bool {
    location()
        .is_ok_and(|loc| loc.format == Format::Bundle && !loc.root().join(linux::RECEIPT).exists())
}

#[cfg(unix)]
pub fn install_for_user() -> Result<(), AppError> {
    linux::install().map_err(app_error)
}

/// Runs before either the daemon or the GUI opens IPC. Keep a shared file
/// lock until process exit, including when the GUI is started via a symlink.
pub fn handle_args() -> bool {
    let arg = env::args_os().nth(1);
    let arg = arg.as_deref().and_then(|s| s.to_str());
    let result = match arg {
        Some(transaction::WORKER) => transaction::worker(),
        #[cfg(unix)]
        Some("--install-for-user") => {
            if let Err(error) = install_for_user() {
                eprintln!("{error}");
                process::exit(1);
            }
            return true;
        }
        #[cfg(unix)]
        Some("--uninstall-for-user") => linux::uninstall(),
        Some("--core-watch" | "--proxy-watch" | "--script-worker" | "cli") => return false,
        _ => match startup() {
            Ok(handled) => return handled,
            Err(error) => Err(error),
        },
    };
    if let Err(error) = result {
        eprintln!("Verge: {error}");
        process::exit(1);
    }
    true
}

fn startup() -> io::Result<bool> {
    let loc = location()?;
    if is_system_package() {
        return Ok(false);
    }
    if transaction::recover(loc)? {
        return Ok(true);
    }
    let active = File::open(&loc.entry)?;
    active.try_lock_shared()?;
    let _ = LIFETIME.set(active);
    Ok(false)
}
