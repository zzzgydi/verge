//! Build identity is independent of optimization and inherited by every process.
use crate::domain::{AppError, ErrorCode};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppChannel {
    Stable,
    Dev,
}

impl AppChannel {
    pub fn current() -> Self {
        match env!("VERGE_BUILD_CHANNEL") {
            "dev" => Self::Dev,
            _ => Self::Stable,
        }
    }
    pub fn is_dev(self) -> bool {
        self == Self::Dev
    }
    pub fn name(self) -> &'static str {
        if self.is_dev() { "Verge Dev" } else { "Verge" }
    }
    pub fn id(self) -> &'static str {
        if self.is_dev() { "dev" } else { "stable" }
    }
    pub fn network_service(self) -> &'static str {
        if self.is_dev() {
            "com.zzzgydi.verge.dev.network"
        } else {
            "com.zzzgydi.verge.network"
        }
    }
    pub fn data_directory(
        self,
        home: &Path,
        override_path: Option<&Path>,
    ) -> Result<PathBuf, AppError> {
        let support = home.join("Library/Application Support");
        let path =
            override_path.map_or_else(|| resolve_path(&support.join(self.name())), resolve_path)?;
        if self.is_dev() {
            let stable = resolve_path(&support.join("Verge"))?;
            if path.starts_with(&stable) || stable.starts_with(&path) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Verge Dev cannot use the production data directory or its parent/children",
                ));
            }
        }
        #[cfg(unix)]
        {
            let paths = crate::config::DataPaths::new(&path);
            for socket in [paths.mihomo_control_socket(), paths.daemon_socket()] {
                if socket.as_os_str().len() >= 104 {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Verge data directory is too long for Unix sockets",
                    ));
                }
            }
        }
        Ok(path)
    }
}

pub fn dev_restriction() -> AppError {
    AppError::new(
        ErrorCode::PermissionDenied,
        "Verge Dev keeps system proxy, TUN, helper, login items and app updates under the installed app's control",
    )
}

// Resolve existing ancestors before creating anything, including symlinks and .. .
fn resolve_path(path: &Path) -> Result<PathBuf, AppError> {
    if !path.is_absolute() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "VERGE_DATA_DIR must be an absolute path",
        ));
    }
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            other => resolved.push(other.as_os_str()),
        }
        match std::fs::symlink_metadata(&resolved) {
            Ok(_) => {
                let canonical = resolved
                    .canonicalize()
                    .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
                resolved = clean_windows_path(canonical);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AppError::new(ErrorCode::StorageFailed, e.to_string())),
        }
    }
    Ok(clean_windows_path(resolved))
}

/// Strip Windows verbatim path prefixes produced by `std::fs::canonicalize()`.
/// Go runtimes (Mihomo bbolt `cache.db`) and Windows shell launchers reject
/// `\\?\` prefixes on ordinary drive paths.
pub(crate) fn clean_windows_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(raw) = path.to_str() {
            let cleaned = strip_windows_verbatim_prefix(raw);
            if cleaned.len() != raw.len() {
                return PathBuf::from(cleaned);
            }
        }
    }
    path
}

#[cfg(any(windows, test))]
pub(crate) fn strip_windows_verbatim_prefix(raw: &str) -> String {
    // Keep verbatim prefix for paths that require it under Win32 (MAX_PATH /
    // trailing space or dot in any path component).
    let needs_verbatim = |candidate: &str| -> bool {
        candidate.len() >= 248
            || candidate
                .split(['\\', '/'])
                .any(|seg| seg.ends_with(' ') || (seg.ends_with('.') && seg != "." && seg != ".."))
    };
    if raw
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        let candidate = format!(r"\\{}", &raw[8..]);
        if !needs_verbatim(&candidate) {
            return candidate;
        }
        return raw.to_owned();
    }
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && !needs_verbatim(rest)
        {
            return rest.to_owned();
        }
    }
    raw.to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_verbatim_prefix_is_stripped_for_drive_and_unc_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Users\demo\Verge"),
            r"C:\Users\demo\Verge"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\Verge"),
            r"\\server\share\Verge"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\Unc\server\share\Verge"),
            r"\\server\share\Verge"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\Volume{1234}\Verge"),
            r"\\?\Volume{1234}\Verge"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"C:\Users\demo\Verge"),
            r"C:\Users\demo\Verge"
        );
        let long_path = format!(r"\\?\C:\{}", "a".repeat(260));
        assert_eq!(strip_windows_verbatim_prefix(&long_path), long_path);
        let trailing_dot = r"\\?\C:\Users\demo.\Verge";
        assert_eq!(strip_windows_verbatim_prefix(trailing_dot), trailing_dot);
        // UTF-8 multibyte character starting at byte 7 must never panic on prefix check.
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\软件\Verge"),
            r"C:\软件\Verge"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\服务器\共享\软件"),
            r"\\服务器\共享\软件"
        );
    }
    use super::*;
    #[test]
    fn channels_have_separate_data_and_credentials() {
        #[cfg(unix)]
        let home = PathBuf::from("/tmp/verge-channel-home");
        #[cfg(not(unix))]
        let home = std::env::temp_dir().join("verge-channel-home");
        let stable = AppChannel::Stable.data_directory(&home, None).unwrap();
        let dev = AppChannel::Dev.data_directory(&home, None).unwrap();
        assert_ne!(stable, dev);
        assert_ne!(
            AppChannel::Stable.network_service(),
            AppChannel::Dev.network_service()
        );
        for path in [&stable, &stable.join("child"), stable.parent().unwrap()] {
            assert!(AppChannel::Dev.data_directory(&home, Some(path)).is_err());
        }
        assert!(
            AppChannel::Dev
                .data_directory(&home, Some(Path::new("relative")))
                .is_err()
        );
    }
    #[test]
    #[cfg(unix)]
    fn dev_rejects_symlinks_into_production_before_writing() {
        let root = std::env::temp_dir().join(format!("verge-identity-{}", std::process::id()));
        let stable = root.join("Library/Application Support/Verge");
        std::fs::create_dir_all(&stable).unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&stable, &alias).unwrap();
        assert!(AppChannel::Dev.data_directory(&root, Some(&alias)).is_err());
        assert!(
            AppChannel::Dev
                .data_directory(&root, Some(&alias.join("new")))
                .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[cfg(unix)]
    fn unix_socket_length_guard_validates_both_runtime_sockets() {
        let home = PathBuf::from("/tmp/verge-sock-home");
        let base = AppChannel::Stable
            .data_directory(&home, Some(&PathBuf::from("/tmp/v")))
            .unwrap();
        let base_str = base.to_str().unwrap();
        let suffix_len = "/runtime/mihomo.sock"
            .len()
            .max("/runtime/daemon.sock".len());
        // Pad so the longer socket path is exactly 103 bytes (allowed) vs 104 bytes (rejected).
        let exact_ok_pad = 103usize.saturating_sub(base_str.len() + 1 + suffix_len);
        let ok_dir = base.join("a".repeat(exact_ok_pad));
        let resolved_ok = AppChannel::Stable
            .data_directory(&home, Some(&ok_dir))
            .unwrap();
        let ok_paths = crate::config::DataPaths::new(&resolved_ok);
        assert!(ok_paths.mihomo_control_socket().as_os_str().len() < 104);
        assert!(ok_paths.daemon_socket().as_os_str().len() < 104);

        let too_long_dir = base.join("a".repeat(exact_ok_pad + 1));
        let err = AppChannel::Stable
            .data_directory(&home, Some(&too_long_dir))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}
