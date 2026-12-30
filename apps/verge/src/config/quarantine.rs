//! Per-file quarantine for incompatible persisted configuration files during startup.
//!
//! Only regular files (never symlinks, FIFOs, sockets, or directories) that v0.2.0
//! actively reads and that fail due to version, schema, or parse incompatibility are
//! copied with `0600` permissions + `sync_all` into `<data_dir>/backups/incompatible-<timestamp>/`
//! before removing the original path. Non-conflicting legacy files are never touched,
//! and OS / I/O errors (`PermissionDenied`, `ENOSPC`, symlink/FIFO paths, oversized files)
//! are always surfaced as fatal errors without moving or modifying user files.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

use chrono::Local;
use serde::{Deserialize, de::DeserializeOwned};

use crate::domain::{AppError, StartupConfigQuarantineNotice};

use super::{DataPaths, atomic_write_private, storage_error};

const MAX_COLLISION_ATTEMPTS: usize = 1000;
const MAX_SAFE_SUMMARY_CHARS: usize = 200;

/// Distinguishes fatal I/O or system failures from format/version/schema incompatibility.
#[derive(Debug)]
pub(crate) enum ConfigLoadError {
    /// OS I/O error (`PermissionDenied`, `ENOSPC`, symlink/FIFO/non-regular file, size cap)
    /// or external system error (e.g. Keychain unavailable). Must NEVER trigger quarantine.
    Fatal(AppError),
    /// Parse, unsupported version, or schema/field validation failure on a regular file Verge reads.
    Incompatible(AppError),
}

impl ConfigLoadError {
    pub(crate) fn into_app_error(self) -> AppError {
        match self {
            Self::Fatal(error) | Self::Incompatible(error) => error,
        }
    }
}

pub(crate) enum JsonVersion {
    Required(u32),
    DefaultToCurrent(u32),
}

/// Check the version before interpreting any other fields using the current schema.
pub(crate) fn parse_versioned_json<T: DeserializeOwned>(
    bytes: &[u8],
    version: JsonVersion,
    invalid: impl Fn(serde_json::Error) -> AppError,
    unsupported: impl FnOnce(u32) -> AppError,
) -> Result<T, AppError> {
    // The rule set loader exposes Serde's expected type name in its parse errors.
    #[derive(Deserialize)]
    #[serde(rename = "RuleSetsVersionHeader")]
    struct VersionHeader {
        version: u32,
    }

    #[derive(Deserialize)]
    struct OptionalVersionHeader {
        #[serde(default, deserialize_with = "present_version")]
        version: Option<u32>,
    }

    // Only a missing field may default. An explicit null is still a type error.
    fn present_version<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<u32>, D::Error> {
        u32::deserialize(de).map(Some)
    }

    let (actual, expected) = match version {
        JsonVersion::Required(expected) => {
            let header: VersionHeader = serde_json::from_slice(bytes).map_err(&invalid)?;
            (header.version, expected)
        }
        JsonVersion::DefaultToCurrent(expected) => {
            let header: OptionalVersionHeader = serde_json::from_slice(bytes).map_err(&invalid)?;
            (header.version.unwrap_or(expected), expected)
        }
    };
    if actual != expected {
        return Err(unsupported(actual));
    }
    serde_json::from_slice(bytes).map_err(invalid)
}

/// Deterministic, secret-free JSON parse error summary (never includes raw file values).
pub(crate) fn format_serde_json_error(file_label: &str, error: &serde_json::Error) -> String {
    let category = match error.classify() {
        serde_json::error::Category::Io => "read error",
        serde_json::error::Category::Syntax => "invalid JSON syntax",
        serde_json::error::Category::Data => "invalid JSON structure or field type",
        serde_json::error::Category::Eof => "unexpected end of JSON file",
    };
    format!(
        "{file_label}: {category} at line {}, column {}",
        error.line(),
        error.column()
    )
}

/// Deterministic, secret-free YAML parse error summary (never includes raw file values).
pub(crate) fn format_serde_yaml_error(file_label: &str, error: &serde_yaml::Error) -> String {
    if let Some(location) = error.location() {
        format!(
            "{file_label}: invalid YAML structure at line {}, column {}",
            location.line(),
            location.column()
        )
    } else {
        format!("{file_label}: invalid YAML structure")
    }
}

/// Open a regular file without following symlinks and without blocking on Unix FIFOs.
///
/// Returns `Ok(None)` when `path` does not exist. Rejects symlinks, FIFOs, sockets,
/// device nodes, and directories both before `open` (`symlink_metadata`) and on the
/// opened descriptor (`fstat`).
pub(crate) fn open_regular_file_nonblocking(path: &Path) -> io::Result<Option<File>> {
    let sym_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let file_type = sym_meta.file_type();
    if file_type.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to read symlink path",
        ));
    }
    if !file_type.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to read non-regular file",
        ));
    }

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let fd_meta = file.metadata()?;
    if !fd_meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "opened path is not a regular file",
        ));
    }
    Ok(Some(file))
}

/// Read a regular file for config loading with an optional writer-aligned size cap.
///
/// Missing files return `Ok(None)`. Symlinks, FIFOs, non-regular files, OS I/O errors,
/// and files exceeding `limit` all return `ConfigLoadError::Fatal` so valid large configs
/// or special files are never quarantined.
pub(crate) fn read_config_file(
    path: &Path,
    limit: Option<usize>,
) -> Result<Option<Vec<u8>>, ConfigLoadError> {
    let Some(mut file) = open_regular_file_nonblocking(path)
        .map_err(|error| ConfigLoadError::Fatal(storage_error(error)))?
    else {
        return Ok(None);
    };
    let metadata = file
        .metadata()
        .map_err(|error| ConfigLoadError::Fatal(storage_error(error)))?;
    if let Some(max_bytes) = limit {
        if metadata.len() > max_bytes as u64 {
            return Err(ConfigLoadError::Fatal(storage_error(format!(
                "configuration file exceeds {max_bytes} byte limit"
            ))));
        }
        let mut bytes = Vec::new();
        file.take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| ConfigLoadError::Fatal(storage_error(error)))?;
        if bytes.len() > max_bytes {
            return Err(ConfigLoadError::Fatal(storage_error(format!(
                "configuration file exceeds {max_bytes} byte limit"
            ))));
        }
        Ok(Some(bytes))
    } else {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| ConfigLoadError::Fatal(storage_error(error)))?;
        Ok(Some(bytes))
    }
}

/// Read a bounded regular file for config loading (writer-aligned cap; size cap is `Fatal`).
pub(crate) fn read_bounded_config(
    path: &Path,
    limit: usize,
) -> Result<Option<Vec<u8>>, ConfigLoadError> {
    read_config_file(path, Some(limit))
}

/// Shared per-startup quarantine session that backs up incompatible config files into
/// one timestamped directory under `<data_dir>/backups/incompatible-<timestamp>/`.
#[derive(Debug)]
pub(crate) struct StartupQuarantineSession {
    data_dir: PathBuf,
    timestamp: String,
    backup_root: Option<PathBuf>,
    files: Vec<String>,
}

impl StartupQuarantineSession {
    pub(crate) fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self::with_timestamp(data_dir, Local::now().format("%Y%m%d-%H%M%S").to_string())
    }

    fn with_timestamp(data_dir: impl Into<PathBuf>, timestamp: String) -> Self {
        Self {
            data_dir: data_dir.into(),
            timestamp,
            backup_root: None,
            files: Vec::new(),
        }
    }

    /// Run `load(file_path)`. On `ConfigLoadError::Incompatible`, back up only `file_path`
    /// into the session's timestamped backup root and return `default()`.
    /// On `ConfigLoadError::Fatal`, leave `file_path` untouched and return the error.
    pub(crate) fn load_or_quarantine<T>(
        &mut self,
        file_path: &Path,
        load: impl FnOnce(&Path) -> Result<T, ConfigLoadError>,
        default: impl FnOnce() -> T,
    ) -> Result<T, AppError> {
        match load(file_path) {
            Ok(value) => Ok(value),
            Err(ConfigLoadError::Fatal(error)) => Err(error),
            Err(ConfigLoadError::Incompatible(reason)) => {
                self.quarantine_file(file_path, &reason)?;
                Ok(default())
            }
        }
    }

    pub(crate) fn quarantine_file(
        &mut self,
        file_path: &Path,
        reason: &AppError,
    ) -> Result<(), AppError> {
        let rel_path = normalized_relative_path(&self.data_dir, file_path)?;
        // Never quarantine symlinks or non-regular files.
        let sym_meta = fs::symlink_metadata(file_path).map_err(storage_error)?;
        if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
            return Err(storage_error(format!(
                "refusing to quarantine non-regular or symlink path: {}",
                slash_path(&rel_path)
            )));
        }

        let backup_root = self.ensure_backup_root()?.to_path_buf();
        let dest = backup_root.join(&rel_path);
        if let Some(parent) = dest.parent() {
            ensure_private_dir_no_symlinks(&backup_root, parent).map_err(storage_error)?;
        }
        backup_and_remove_regular_file(file_path, &dest).map_err(storage_error)?;

        let rel_display = slash_path(&rel_path);
        if !self.files.iter().any(|existing| existing == &rel_display) {
            self.files.push(rel_display.clone());
        }
        eprintln!(
            "[verge] [warn] quarantined incompatible config {rel_display} -> {} ({})",
            dest.display(),
            sanitize_log_reason(&reason.message)
        );
        Ok(())
    }

    pub(crate) fn into_notice(self) -> Option<StartupConfigQuarantineNotice> {
        let backup_root = self.backup_root?;
        if self.files.is_empty() {
            return None;
        }
        Some(StartupConfigQuarantineNotice {
            backup_dir: backup_root.to_string_lossy().into_owned(),
            files: self.files,
        })
    }

    fn ensure_backup_root(&mut self) -> Result<&Path, AppError> {
        if self.backup_root.is_none() {
            let backups_dir = DataPaths::new(&self.data_dir).backups_dir();
            ensure_private_dir_no_symlinks(&self.data_dir, &backups_dir).map_err(storage_error)?;
            let created =
                create_unique_backup_dir(&backups_dir, &self.timestamp).map_err(storage_error)?;
            self.backup_root = Some(created);
        }
        Ok(self
            .backup_root
            .as_deref()
            .expect("backup_root initialized"))
    }
}

/// Ensure `target` (under `base`) exists as a private `0700` directory, rejecting any
/// symlink on `target` or any intermediate component below `base`.
pub(crate) fn ensure_private_dir_no_symlinks(base: &Path, target: &Path) -> io::Result<()> {
    let rel = target.strip_prefix(base).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "target directory is outside base directory",
        )
    })?;
    let mut current = base.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                match fs::symlink_metadata(&current) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "refusing to traverse symlink in backups path",
                            ));
                        }
                        if !meta.file_type().is_dir() {
                            return Err(io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                "expected directory in backups path",
                            ));
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir(&current)?;
                    }
                    Err(error) => return Err(error),
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&current, fs::Permissions::from_mode(0o700))?;
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid path component in backups path",
                ));
            }
        }
    }
    Ok(())
}

fn create_unique_backup_dir(backups_dir: &Path, timestamp: &str) -> io::Result<PathBuf> {
    for attempt in 0..MAX_COLLISION_ATTEMPTS {
        let name = if attempt == 0 {
            format!("incompatible-{timestamp}")
        } else {
            format!("incompatible-{timestamp}-{}", attempt + 1)
        };
        let candidate = backups_dir.join(name);
        match fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
                }
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique incompatible-config backup directory",
    ))
}

fn normalized_relative_path(data_dir: &Path, file_path: &Path) -> Result<PathBuf, AppError> {
    let rel = file_path.strip_prefix(data_dir).map_err(|_| {
        storage_error(format!(
            "refusing to quarantine path outside data directory: {}",
            file_path.display()
        ))
    })?;
    let mut clean = PathBuf::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(storage_error(format!(
                    "refusing to quarantine non-relative path: {}",
                    file_path.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(storage_error("refusing to quarantine empty relative path"));
    }
    Ok(clean)
}

fn slash_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Back up a regular file into `dest` with `0600` permissions and `sync_all`, verify the
/// backup is readable, and only then remove `source`.
///
/// Using atomic private write + fsync before removing `source` avoids symlink-target
/// mutation, cross-device `EXDEV` failures, and `EPERM` on `chmod` after `rename` has
/// already removed `source`.
fn backup_and_remove_regular_file(source: &Path, dest: &Path) -> io::Result<()> {
    let mut src = open_regular_file_nonblocking(source)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "source configuration file disappeared before quarantine",
        )
    })?;
    let mut bytes = Vec::new();
    src.read_to_end(&mut bytes)?;
    drop(src);

    atomic_write_private(dest, &bytes)?;
    let dest_meta = fs::symlink_metadata(dest)?;
    if dest_meta.file_type().is_symlink() || !dest_meta.file_type().is_file() {
        return Err(io::Error::other("verified backup is not a regular file"));
    }
    if let Err(remove_error) = fs::remove_file(source) {
        let _ = fs::remove_file(dest);
        return Err(remove_error);
    }
    Ok(())
}

/// Secondary defense-in-depth sanitizer for startup error summaries and quarantine logs.
///
/// Primary protection is source-level deterministic error formatting (never embedding raw
/// file values in JSON/YAML parse errors). As an additional guardrail, this strips quoted
/// literal values, auth scheme tokens (`Bearer <tok>`, `Basic <tok>`), URLs, and key=value
/// credential assignments so no secret value can reach `verge.log`, `daemon-startup-error.txt`,
/// or the native startup error dialog.
pub(crate) fn sanitize_log_reason(raw: &str) -> String {
    let collapsed: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let stripped_quotes = strip_quoted_literals(&collapsed);
    let mut out = Vec::new();
    let mut redact_next = false;
    for token in stripped_quotes.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        let trimmed_lower = lower.trim_end_matches([':', ',', ';']);
        let is_auth_keyword = matches!(
            trimmed_lower,
            "bearer" | "basic" | "authorization" | "token" | "secret" | "password"
        );
        if is_auth_keyword {
            out.push("[REDACTED]");
            redact_next = true;
            continue;
        }
        if redact_next {
            out.push("[REDACTED]");
            redact_next = false;
            continue;
        }
        if lower.contains("://")
            || lower.contains("token=")
            || lower.contains("secret=")
            || lower.contains("password=")
            || lower.contains("authorization:")
            || lower.contains("bearer")
        {
            out.push("[REDACTED]");
            continue;
        }
        out.push(token);
    }
    let joined = out.join(" ");
    let truncated: String = joined.chars().take(MAX_SAFE_SUMMARY_CHARS).collect();
    if truncated.trim().is_empty() {
        "incompatible configuration".into()
    } else {
        truncated
    }
}

fn strip_quoted_literals(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '`' {
            let delimiter = ch;
            result.push_str("[REDACTED]");
            let mut escaped = false;
            for inner in chars.by_ref() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if inner == '\\' && delimiter == '"' {
                    escaped = true;
                    continue;
                }
                if inner == delimiter {
                    break;
                }
            }
        } else {
            result.push(ch);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ErrorCode;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir().join(format!(
                "verge-quarantine-{label}-{}-{}",
                std::process::id(),
                hex::encode(nonce)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
                let backups = self.0.join("backups");
                if backups.exists() && !backups.is_symlink() {
                    let _ = fs::set_permissions(&backups, fs::Permissions::from_mode(0o700));
                }
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn quarantine_moves_only_target_file_with_private_permissions_and_collision_suffix() {
        let dir = TempDir::new("basic");
        let paths = DataPaths::new(&dir.0);
        fs::create_dir_all(paths.profiles_dir()).unwrap();
        let manifest = paths.profiles_manifest_file();
        fs::write(&manifest, r#"{"version":1}"#).unwrap();
        let legacy = dir.0.join("profiles.yaml");
        fs::write(&legacy, "legacy: true\n").unwrap();

        let existing_slot = paths.backups_dir().join("incompatible-20261230-120000");
        fs::create_dir_all(&existing_slot).unwrap();

        let mut session =
            StartupQuarantineSession::with_timestamp(&dir.0, "20261230-120000".into());
        session
            .quarantine_file(
                &manifest,
                &AppError::new(ErrorCode::StorageFailed, "unsupported manifest version 1"),
            )
            .unwrap();

        assert!(!manifest.exists());
        assert_eq!(fs::read_to_string(&legacy).unwrap(), "legacy: true\n");

        let notice = session.into_notice().expect("quarantine notice");
        let backup_root = PathBuf::from(&notice.backup_dir);
        assert_eq!(
            backup_root,
            paths.backups_dir().join("incompatible-20261230-120000-2")
        );
        assert_eq!(notice.files, vec!["profiles/profiles.json".to_string()]);
        let backed_up = backup_root.join("profiles/profiles.json");
        assert_eq!(fs::read_to_string(&backed_up).unwrap(), r#"{"version":1}"#);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&backup_root).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(backed_up.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&backed_up).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn read_bounded_config_distinguishes_missing_fatal_and_oversized_as_fatal() {
        let dir = TempDir::new("bounded");
        assert!(
            read_bounded_config(&dir.0.join("missing.json"), 64)
                .unwrap()
                .is_none()
        );

        let subdir = dir.0.join("subdir");
        fs::create_dir_all(&subdir).unwrap();
        assert!(matches!(
            read_bounded_config(&subdir, 64),
            Err(ConfigLoadError::Fatal(_))
        ));

        let big = dir.0.join("big.json");
        fs::write(&big, vec![b'a'; 128]).unwrap();
        assert!(matches!(
            read_bounded_config(&big, 64),
            Err(ConfigLoadError::Fatal(_))
        ));
    }

    #[test]
    #[cfg(unix)]
    fn symlink_source_and_symlink_backups_dir_are_rejected_without_mutation() {
        use std::os::unix::fs::symlink;

        let dir = TempDir::new("symlink-guard");
        let paths = DataPaths::new(&dir.0);
        fs::create_dir_all(paths.config_dir()).unwrap();

        let outside = TempDir::new("symlink-outside");
        let target_file = outside.0.join("real-settings.json");
        fs::write(&target_file, "{corrupt").unwrap();
        let link_settings = paths.settings_file();
        symlink(&target_file, &link_settings).unwrap();

        // Reading a symlink config file must fail as Fatal (never Incompatible).
        assert!(matches!(
            read_config_file(&link_settings, None),
            Err(ConfigLoadError::Fatal(_))
        ));
        let mut session = StartupQuarantineSession::new(&dir.0);
        assert!(
            session
                .quarantine_file(
                    &link_settings,
                    &AppError::new(ErrorCode::StorageFailed, "corrupt"),
                )
                .is_err()
        );
        assert!(link_settings.is_symlink());
        assert_eq!(fs::read_to_string(&target_file).unwrap(), "{corrupt");

        // Now test regular source with symlink `<data_dir>/backups` pointing outside.
        fs::remove_file(&link_settings).unwrap();
        fs::write(&link_settings, "{corrupt").unwrap();
        symlink(&outside.0, paths.backups_dir()).unwrap();

        let mut session2 = StartupQuarantineSession::new(&dir.0);
        assert!(
            session2
                .quarantine_file(
                    &link_settings,
                    &AppError::new(ErrorCode::StorageFailed, "corrupt"),
                )
                .is_err()
        );
        assert_eq!(fs::read_to_string(&link_settings).unwrap(), "{corrupt");
        assert!(
            fs::read_dir(&outside.0)
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| entry.file_name() == "real-settings.json"),
            "symlinked backups dir must not receive quarantined files"
        );
    }

    #[test]
    #[cfg(unix)]
    fn unix_fifo_is_rejected_without_blocking() {
        use std::ffi::CString;

        let dir = TempDir::new("fifo-guard");
        let fifo_path = dir.0.join("settings.json");
        let c_path = CString::new(fifo_path.to_str().unwrap()).unwrap();
        let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo failed");

        let result = read_config_file(&fifo_path, Some(1024));
        assert!(matches!(result, Err(ConfigLoadError::Fatal(_))));
    }

    #[test]
    fn quarantine_never_deletes_source_if_backup_dir_fails() {
        let dir = TempDir::new("backup-fail");
        let paths = DataPaths::new(&dir.0);
        fs::create_dir_all(paths.config_dir()).unwrap();
        let settings = paths.settings_file();
        fs::write(&settings, "{corrupt").unwrap();
        fs::write(paths.backups_dir(), "blocking-file").unwrap();

        let mut session = StartupQuarantineSession::new(&dir.0);
        let err = session
            .quarantine_file(
                &settings,
                &AppError::new(ErrorCode::StorageFailed, "corrupt json"),
            )
            .expect_err("backup failure must abort quarantine");
        assert_eq!(err.code, ErrorCode::StorageFailed);
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{corrupt");
    }

    #[test]
    fn deterministic_json_error_and_sanitizer_never_leak_credentials() {
        let raw_secret = "verge_super_secret_token_999";
        let payload = format!(r#"{{"version":1,"settings":"{raw_secret}"}}"#);
        let serde_err = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
            &payload[..payload.len() - 1],
        )
        .unwrap_err();
        let formatted = format_serde_json_error("mcp-state.json", &serde_err);
        assert!(!formatted.contains(raw_secret));
        assert!(formatted.contains("mcp-state.json"));
        assert!(formatted.contains("line 1"));

        let cleaned = sanitize_log_reason(
            "Authorization: Bearer EXAMPLE_SECRET_TOKEN invalid type: string \"TOP_SECRET\" https://user:pass@example.com/sub?token=abc\nnext",
        );
        assert!(!cleaned.contains("EXAMPLE_SECRET_TOKEN"));
        assert!(!cleaned.contains("TOP_SECRET"));
        assert!(!cleaned.contains("example.com"));
        assert!(!cleaned.contains('\n'));
    }
}
