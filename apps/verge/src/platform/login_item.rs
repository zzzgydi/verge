#[cfg(target_os = "macos")]
mod macos {
    use auto_launch::{AutoLaunch, MacOSLaunchMode};
    use smappservice_rs::{AppService, ServiceManagementError, ServiceStatus, ServiceType};

    use crate::domain::{AppError, ErrorCode};

    use super::super::{LoginItemService, LoginMode};

    /// Registers the current main `.app` through auto-launch's SMAppService backend.
    /// Login starts the normal GUI entry point, which connects to or starts the daemon.
    pub struct AutoLaunchLoginItem {
        backend: NativeRegistration,
    }

    impl AutoLaunchLoginItem {
        pub fn new() -> Self {
            Self {
                backend: NativeRegistration(AutoLaunch::new(
                    "",
                    "",
                    MacOSLaunchMode::SMAppService,
                    &[] as &[&str],
                    &[] as &[&str],
                    "",
                )),
            }
        }
    }

    impl Default for AutoLaunchLoginItem {
        fn default() -> Self {
            Self::new()
        }
    }

    impl LoginItemService for AutoLaunchLoginItem {
        fn status(&mut self) -> Result<LoginMode, AppError> {
            enabled_from_status(
                self.backend.status(),
                super::super::current_app_bundle().is_some(),
            )
            .map(LoginMode::from_enabled)
        }

        fn set_mode(&mut self, mode: LoginMode) -> Result<(), AppError> {
            set_registration(
                &mut self.backend,
                mode.enabled(),
                super::super::current_app_bundle().is_some(),
            )
        }
    }

    trait Registration {
        fn status(&self) -> ServiceStatus;
        fn set_enabled(&mut self, enabled: bool) -> auto_launch::Result<()>;
    }

    struct NativeRegistration(AutoLaunch);

    impl Registration for NativeRegistration {
        fn status(&self) -> ServiceStatus {
            // auto-launch 0.6 exposes only is_enabled(). Use its underlying crate to
            // distinguish pending approval from unregistered and missing services.
            AppService::new(ServiceType::MainApp).status()
        }

        fn set_enabled(&mut self, enabled: bool) -> auto_launch::Result<()> {
            if enabled {
                self.0.enable()
            } else {
                self.0.disable()
            }
        }
    }

    fn enabled_from_status(status: ServiceStatus, bundled: bool) -> Result<bool, AppError> {
        match status {
            ServiceStatus::Enabled => Ok(true),
            ServiceStatus::RequiresApproval | ServiceStatus::NotRegistered => Ok(false),
            // A newly installed bundle may have no login item until register()
            // succeeds for the first time. Never register from a status read.
            ServiceStatus::NotFound if bundled => Ok(false),
            ServiceStatus::NotFound => Err(login_item_error(
                "read status",
                "the main app service was not found (not running from a bundled .app?)",
            )),
        }
    }

    fn set_registration(
        backend: &mut impl Registration,
        enabled: bool,
        bundled: bool,
    ) -> Result<(), AppError> {
        if !bundled {
            return Err(login_item_error(
                "change",
                "launch at login requires running from a bundled .app",
            ));
        }
        let status = backend.status();
        if (enabled && status == ServiceStatus::Enabled)
            || (!enabled
                && matches!(
                    status,
                    ServiceStatus::NotRegistered | ServiceStatus::NotFound
                ))
        {
            return Ok(());
        }
        // A pending registration already exists. Registering it again cannot grant
        // consent; disabling it must still unregister, despite is_enabled() == false.
        if enabled && status == ServiceStatus::RequiresApproval {
            return Err(approval_required());
        }
        let operation = if enabled { "enable" } else { "disable" };
        backend
            .set_enabled(enabled)
            .map_err(|error| registration_error(operation, error))?;
        match (enabled, backend.status()) {
            (true, ServiceStatus::Enabled) | (false, ServiceStatus::NotRegistered) => Ok(()),
            (true, ServiceStatus::RequiresApproval) => Err(approval_required()),
            _ => Err(login_item_error(
                operation,
                "the system did not apply the requested login item state",
            )),
        }
    }

    fn approval_required() -> AppError {
        login_item_error(
            "enable",
            "allow Verge in System Settings > General > Login Items",
        )
    }

    fn registration_error(operation: &str, error: auto_launch::Error) -> AppError {
        let detail = match error {
            auto_launch::Error::SMAppServiceRegistrationFailed(code)
            | auto_launch::Error::SMAppServiceUnregistrationFailed(code) => {
                let cause = ServiceManagementError::try_from(code)
                    .unwrap_or(ServiceManagementError::Unknown(code));
                format!("{cause} (ServiceManagement code {code})")
            }
            error => error.to_string(),
        };
        login_item_error(operation, &detail)
    }

    fn login_item_error(operation: &str, detail: &str) -> AppError {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("launch at login {operation} failed: {detail}"),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        struct FakeRegistration {
            status: ServiceStatus,
            after_change: ServiceStatus,
            failure: Option<auto_launch::Error>,
            calls: Vec<bool>,
        }

        impl FakeRegistration {
            fn new(status: ServiceStatus, after_change: ServiceStatus) -> Self {
                Self {
                    status,
                    after_change,
                    failure: None,
                    calls: Vec::new(),
                }
            }
        }

        impl Registration for FakeRegistration {
            fn status(&self) -> ServiceStatus {
                self.status
            }

            fn set_enabled(&mut self, enabled: bool) -> auto_launch::Result<()> {
                self.calls.push(enabled);
                if let Some(error) = self.failure.take() {
                    return Err(error);
                }
                self.status = self.after_change;
                Ok(())
            }
        }

        #[test]
        fn first_registration_accepts_not_found_only_for_a_bundle() {
            let mut backend =
                FakeRegistration::new(ServiceStatus::NotRegistered, ServiceStatus::Enabled);
            assert!(
                set_registration(&mut backend, true, false)
                    .unwrap_err()
                    .message
                    .contains("bundled .app")
            );
            backend.status = ServiceStatus::NotFound;
            assert!(enabled_from_status(backend.status, false).is_err());
            assert!(!enabled_from_status(backend.status, true).unwrap());
            assert!(set_registration(&mut backend, true, false).is_err());
            set_registration(&mut backend, false, true).unwrap();
            assert!(backend.calls.is_empty());
            set_registration(&mut backend, true, true).unwrap();
            assert_eq!(backend.calls, [true]);
            assert_eq!(backend.status, ServiceStatus::Enabled);

            let mut missing =
                FakeRegistration::new(ServiceStatus::NotFound, ServiceStatus::NotFound);
            assert!(set_registration(&mut missing, true, true).is_err());
            assert_eq!(missing.calls, [true]);
        }

        #[test]
        fn registration_is_idempotent_and_verifies_both_changes() {
            let mut backend =
                FakeRegistration::new(ServiceStatus::NotRegistered, ServiceStatus::Enabled);
            set_registration(&mut backend, false, true).unwrap();
            set_registration(&mut backend, true, true).unwrap();
            set_registration(&mut backend, true, true).unwrap();
            backend.after_change = ServiceStatus::NotRegistered;
            set_registration(&mut backend, false, true).unwrap();
            assert_eq!(backend.calls, [true, false]);
            backend.after_change = ServiceStatus::NotRegistered;
            assert!(set_registration(&mut backend, true, true).is_err());
            backend.status = ServiceStatus::Enabled;
            backend.after_change = ServiceStatus::Enabled;
            assert!(set_registration(&mut backend, false, true).is_err());
        }

        #[test]
        fn pending_registration_requires_approval_but_can_be_removed() {
            let mut backend = FakeRegistration::new(
                ServiceStatus::NotRegistered,
                ServiceStatus::RequiresApproval,
            );
            assert!(
                set_registration(&mut backend, true, true)
                    .unwrap_err()
                    .message
                    .contains("System Settings")
            );
            assert!(!enabled_from_status(backend.status, true).unwrap());
            assert!(
                set_registration(&mut backend, true, true)
                    .unwrap_err()
                    .message
                    .contains("System Settings")
            );
            assert_eq!(backend.calls, [true]);
            backend.after_change = ServiceStatus::NotRegistered;
            set_registration(&mut backend, false, true).unwrap();
            assert_eq!(backend.calls, [true, false]);
        }

        #[test]
        fn registration_errors_keep_native_reason_and_code() {
            let mut backend =
                FakeRegistration::new(ServiceStatus::NotRegistered, ServiceStatus::Enabled);
            let code = ServiceManagementError::InvalidSignature.code();
            backend.failure = Some(auto_launch::Error::SMAppServiceRegistrationFailed(code));
            let error = set_registration(&mut backend, true, true).unwrap_err();
            assert_eq!(error.code, ErrorCode::PlatformFailed);
            assert!(error.message.contains("signature"));
            assert!(error.message.contains(&code.to_string()));
            assert_eq!(backend.status, ServiceStatus::NotRegistered);
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::AutoLaunchLoginItem;

#[cfg(any(target_os = "windows", target_os = "linux", test))]
mod desktop {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    use super::super::LoginItemService;
    use super::super::LoginMode;
    use crate::domain::{AppError, ErrorCode};

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub struct AutoLaunchLoginItem {
        backend: NativeDesktopAutoLaunch,
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    impl AutoLaunchLoginItem {
        pub fn new() -> Self {
            Self {
                backend: NativeDesktopAutoLaunch,
            }
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    impl Default for AutoLaunchLoginItem {
        fn default() -> Self {
            Self::new()
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    impl LoginItemService for AutoLaunchLoginItem {
        fn status(&mut self) -> Result<LoginMode, AppError> {
            self.backend.mode()
        }

        fn set_mode(&mut self, mode: LoginMode) -> Result<(), AppError> {
            set_desktop_registration(&mut self.backend, mode)
        }
    }

    trait DesktopAutoLaunchBackend {
        fn mode(&self) -> Result<LoginMode, AppError>;
        fn enable(&mut self, mode: LoginMode, already_enabled: bool) -> Result<(), AppError>;
        fn disable(&mut self) -> Result<(), AppError>;
    }

    #[cfg(any(target_os = "windows", test))]
    fn quote_windows_autostart_path(path: &str) -> Result<String, AppError> {
        if path.is_empty() || path.chars().any(|c| c.is_control() || c == '"') {
            return Err(login_item_error(
                "resolve executable",
                "executable path contains invalid characters",
            ));
        }
        if path.chars().any(char::is_whitespace) {
            Ok(format!("\"{path}\""))
        } else {
            Ok(path.to_owned())
        }
    }

    #[cfg(any(target_os = "windows", test))]
    fn windows_run_command(path: &str, mode: LoginMode) -> Result<String, AppError> {
        let exe = quote_windows_autostart_path(path)?;
        Ok(if mode == LoginMode::Tray {
            format!("{exe} --daemon")
        } else {
            exe
        })
    }

    #[cfg(any(target_os = "windows", test))]
    fn parse_windows_run_command(raw: &str) -> Option<(&str, &str)> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(after_open) = trimmed.strip_prefix('"') {
            let end = after_open.find('"')?;
            let exe = &after_open[..end];
            if exe.is_empty() {
                return None;
            }
            let args = after_open[end + 1..].trim();
            return Some((exe, args));
        }
        if !trimmed.chars().any(char::is_whitespace) {
            return Some((trimmed, ""));
        }
        // Handle unquoted paths with spaces (e.g. `C:\Program Files\Verge\verge-gpui.exe --daemon`).
        let lower = trimmed.to_ascii_lowercase();
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(".exe") {
            let end = search_from + rel + 4;
            let boundary_ok = trimmed[end..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace);
            if boundary_ok {
                return Some((trimmed[..end].trim(), trimmed[end..].trim()));
            }
            search_from = end;
        }
        let split = trimmed.find(char::is_whitespace)?;
        Some((&trimmed[..split], trimmed[split..].trim()))
    }

    #[cfg(any(target_os = "windows", test))]
    fn normalize_windows_exe_path(raw: &str) -> String {
        crate::identity::strip_windows_verbatim_prefix(raw.trim())
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }

    #[cfg(any(target_os = "windows", test))]
    fn windows_run_entry_matches_exe(exe: &str, current_exe: &std::path::Path) -> bool {
        let expected = normalize_windows_exe_path(&current_exe.to_string_lossy());
        if expected.is_empty() {
            return false;
        }
        if normalize_windows_exe_path(exe) == expected {
            return true;
        }
        #[cfg(target_os = "windows")]
        if let (Ok(registered), Ok(current)) =
            (std::fs::canonicalize(exe), std::fs::canonicalize(current_exe))
        {
            return normalize_windows_exe_path(&registered.to_string_lossy())
                == normalize_windows_exe_path(&current.to_string_lossy());
        }
        false
    }

    /// Windows `Explorer\StartupApproved\Run` stores a 12-byte `REG_BINARY` record whose
    /// first byte indicates enabled when even (`0x02`/`0x06`) and disabled when odd
    /// (`0x03`/`0x01`/`0x07`), regardless of whether bytes 4..12 hold a zero or non-zero FILETIME.
    #[cfg(any(target_os = "windows", test))]
    fn is_windows_startup_approved_enabled(bytes: &[u8]) -> bool {
        bytes.first().is_none_or(|flag| (flag & 1) == 0)
    }

    #[cfg(any(target_os = "windows", test))]
    fn windows_autostart_mode(
        run_entry: Option<&str>,
        startup_approved: Option<&[u8]>,
        current_exe: &std::path::Path,
    ) -> LoginMode {
        let Some((exe, args)) = run_entry.and_then(parse_windows_run_command) else {
            return LoginMode::Disabled;
        };
        if !startup_approved.is_none_or(is_windows_startup_approved_enabled)
            || !windows_run_entry_matches_exe(exe, current_exe)
        {
            return LoginMode::Disabled;
        }
        match args {
            "" => LoginMode::Window,
            "--daemon" => LoginMode::Tray,
            _ => LoginMode::Disabled,
        }
    }

    #[cfg(any(target_os = "linux", test))]
    fn quote_xdg_exec_path(path: &str) -> Result<String, AppError> {
        if path.is_empty() || path.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
            return Err(login_item_error(
                "resolve executable",
                "executable path contains invalid characters",
            ));
        }
        let needs_quotes = path
            .chars()
            .any(|c| " \t\"'\\><~|&;$*?#()`".contains(c));
        if !needs_quotes {
            return Ok(path.replace('%', "%%"));
        }
        let mut out = String::from("\"");
        for ch in path.chars() {
            match ch {
                '\\' => out.push_str("\\\\\\\\"),
                '"' | '`' | '$' => {
                    out.push_str("\\\\");
                    out.push(ch);
                }
                '%' => out.push_str("%%"),
                _ => out.push(ch),
            }
        }
        out.push('"');
        Ok(out)
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    struct NativeDesktopAutoLaunch;

    #[cfg(target_os = "windows")]
    mod windows_registry_backend {
        use super::*;
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS},
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ,
                REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
                RegQueryValueExW, RegSetValueExW,
            },
        };

        const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        const STARTUP_APPROVED_SUBKEY: &str =
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
        const STARTUP_APPROVED_ENABLED: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

        struct RegKey(HKEY);

        impl Drop for RegKey {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe {
                        let _ = RegCloseKey(self.0);
                    }
                }
            }
        }

        fn wide_null(value: &str) -> Vec<u16> {
            OsStr::new(value)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        fn open_hkcu(subkey: &str, access: u32, operation: &str) -> Result<Option<RegKey>, AppError> {
            let subkey_w = wide_null(subkey);
            let mut key: HKEY = std::ptr::null_mut();
            let status = unsafe {
                RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, access, &raw mut key)
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if status != ERROR_SUCCESS {
                return Err(login_item_error(
                    operation,
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ));
            }
            Ok(Some(RegKey(key)))
        }

        fn create_hkcu(subkey: &str, access: u32, operation: &str) -> Result<RegKey, AppError> {
            let subkey_w = wide_null(subkey);
            let mut key: HKEY = std::ptr::null_mut();
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey_w.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    access,
                    std::ptr::null(),
                    &raw mut key,
                    std::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                return Err(login_item_error(
                    operation,
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ));
            }
            Ok(RegKey(key))
        }

        fn query_raw_value(
            key: &RegKey,
            name: &str,
            operation: &str,
        ) -> Result<Option<(u32, Vec<u8>)>, AppError> {
            let name_w = wide_null(name);
            let mut value_type: u32 = 0;
            let mut len: u32 = 0;
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    name_w.as_ptr(),
                    std::ptr::null(),
                    &raw mut value_type,
                    std::ptr::null_mut(),
                    &raw mut len,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
                return Err(login_item_error(
                    operation,
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ));
            }
            let mut buf = vec![0u8; len as usize];
            let mut actual_len = len;
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    name_w.as_ptr(),
                    std::ptr::null(),
                    &raw mut value_type,
                    buf.as_mut_ptr(),
                    &raw mut actual_len,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if status != ERROR_SUCCESS {
                return Err(login_item_error(
                    operation,
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ));
            }
            buf.truncate(actual_len as usize);
            Ok(Some((value_type, buf)))
        }

        fn read_run_entry(app_name: &str) -> Result<Option<String>, AppError> {
            let Some(key) = open_hkcu(RUN_SUBKEY, KEY_READ, "read status")? else {
                return Ok(None);
            };
            let Some((value_type, bytes)) = query_raw_value(&key, app_name, "read status")? else {
                return Ok(None);
            };
            if value_type != REG_SZ && value_type != REG_EXPAND_SZ {
                return Ok(None);
            }
            let wide: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect();
            let trimmed = wide
                .iter()
                .position(|&unit| unit == 0)
                .map_or(&wide[..], |end| &wide[..end]);
            Ok(Some(String::from_utf16_lossy(trimmed)))
        }

        fn read_startup_approved(app_name: &str) -> Result<Option<Vec<u8>>, AppError> {
            let Some(key) = open_hkcu(STARTUP_APPROVED_SUBKEY, KEY_READ, "read status")? else {
                return Ok(None);
            };
            let Some((value_type, bytes)) = query_raw_value(&key, app_name, "read status")? else {
                return Ok(None);
            };
            if value_type != REG_BINARY {
                return Ok(None);
            }
            Ok(Some(bytes))
        }

        fn delete_value_if_present(
            subkey: &str,
            app_name: &str,
            operation: &str,
        ) -> Result<(), AppError> {
            let Some(key) = open_hkcu(subkey, KEY_SET_VALUE, operation)? else {
                return Ok(());
            };
            let name_w = wide_null(app_name);
            let status = unsafe { RegDeleteValueW(key.0, name_w.as_ptr()) };
            if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(login_item_error(
                    operation,
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ))
            }
        }

        pub(super) fn mode() -> Result<LoginMode, AppError> {
            let exe = std::env::current_exe()
                .map(crate::identity::clean_windows_path)
                .map_err(|error| login_item_error("resolve executable", &error.to_string()))?;
            let app_name = crate::identity::AppChannel::current().name();
            let run_entry = read_run_entry(app_name)?;
            let startup_approved = read_startup_approved(app_name)?;
            Ok(windows_autostart_mode(
                run_entry.as_deref(),
                startup_approved.as_deref(),
                &exe,
            ))
        }

        pub(super) fn enable(mode: LoginMode, already_enabled: bool) -> Result<(), AppError> {
            let exe = std::env::current_exe()
                .map(crate::identity::clean_windows_path)
                .map_err(|error| login_item_error("resolve executable", &error.to_string()))?;
            let raw_path = exe.to_str().ok_or_else(|| {
                login_item_error("resolve executable", "executable path is not valid UTF-8")
            })?;
            let command = windows_run_command(raw_path, mode)?;
            let app_name = crate::identity::AppChannel::current().name();
            let name_w = wide_null(app_name);
            let value_w = wide_null(&command);
            let value_bytes: Vec<u8> = value_w
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect();

            let run_key = create_hkcu(RUN_SUBKEY, KEY_SET_VALUE, "enable")?;
            let status = unsafe {
                RegSetValueExW(
                    run_key.0,
                    name_w.as_ptr(),
                    0,
                    REG_SZ,
                    value_bytes.as_ptr(),
                    value_bytes.len() as u32,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(login_item_error(
                    "enable",
                    &std::io::Error::from_raw_os_error(status as i32).to_string(),
                ));
            }

            // A window/tray switch changes only the command. Keep Task Manager's
            // approval record intact, including any concurrent change by the user.
            if !already_enabled
                && let Some(approved_key) =
                    open_hkcu(STARTUP_APPROVED_SUBKEY, KEY_SET_VALUE, "enable")?
            {
                let status = unsafe {
                    RegSetValueExW(
                        approved_key.0,
                        name_w.as_ptr(),
                        0,
                        REG_BINARY,
                        STARTUP_APPROVED_ENABLED.as_ptr(),
                        STARTUP_APPROVED_ENABLED.len() as u32,
                    )
                };
                if status != ERROR_SUCCESS {
                    return Err(login_item_error(
                        "enable",
                        &std::io::Error::from_raw_os_error(status as i32).to_string(),
                    ));
                }
            }
            Ok(())
        }

        pub(super) fn disable() -> Result<(), AppError> {
            let app_name = crate::identity::AppChannel::current().name();
            delete_value_if_present(RUN_SUBKEY, app_name, "disable")?;
            delete_value_if_present(STARTUP_APPROVED_SUBKEY, app_name, "disable")?;
            Ok(())
        }
    }

    #[cfg(target_os = "windows")]
    impl DesktopAutoLaunchBackend for NativeDesktopAutoLaunch {
        fn mode(&self) -> Result<LoginMode, AppError> {
            windows_registry_backend::mode()
        }

        fn enable(&mut self, mode: LoginMode, already_enabled: bool) -> Result<(), AppError> {
            windows_registry_backend::enable(mode, already_enabled)
        }

        fn disable(&mut self) -> Result<(), AppError> {
            windows_registry_backend::disable()
        }
    }

    #[cfg(target_os = "linux")]
    impl NativeDesktopAutoLaunch {
        /// Reading and removing an entry only look at its file, so they pass the
        /// running executable. Only a new entry needs a path that survives upgrades.
        fn build(exe: std::path::PathBuf) -> Result<auto_launch::AutoLaunch, AppError> {
            let raw_path = exe.to_str().ok_or_else(|| {
                login_item_error("resolve executable", "executable path is not valid UTF-8")
            })?;
            let app_name = crate::identity::AppChannel::current().name();
            let quoted_path = quote_xdg_exec_path(raw_path)?;
            Ok(auto_launch::AutoLaunch::new(
                app_name,
                &quoted_path,
                auto_launch::LinuxLaunchMode::XdgAutostart,
                &[] as &[&str],
            ))
        }
    }

    #[cfg(target_os = "linux")]
    impl DesktopAutoLaunchBackend for NativeDesktopAutoLaunch {
        fn mode(&self) -> Result<LoginMode, AppError> {
            Self::build(crate::application::portable_update::restart_path()?)?
                .is_enabled()
                .map(LoginMode::from_enabled)
                .map_err(|error| login_item_error("read status", &error.to_string()))
        }

        fn enable(&mut self, _mode: LoginMode, _already_enabled: bool) -> Result<(), AppError> {
            Self::build(crate::application::portable_update::login_path()?)?
                .enable()
                .map_err(|error| login_item_error("enable", &error.to_string()))
        }

        fn disable(&mut self) -> Result<(), AppError> {
            Self::build(crate::application::portable_update::restart_path()?)?
                .disable()
                .map_err(|error| login_item_error("disable", &error.to_string()))
        }
    }

    fn set_desktop_registration(
        backend: &mut impl DesktopAutoLaunchBackend,
        mode: LoginMode,
    ) -> Result<(), AppError> {
        let current = backend.mode()?;
        if current == mode {
            return Ok(());
        }
        let operation = if mode.enabled() { "enable" } else { "disable" };
        if mode.enabled() {
            backend.enable(mode, current.enabled())?;
        } else {
            backend.disable()?;
        }
        if backend.mode()? != mode {
            return Err(login_item_error(
                operation,
                "the system did not apply the requested login item state",
            ));
        }
        Ok(())
    }

    fn login_item_error(operation: &str, detail: &str) -> AppError {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("launch at login {operation} failed: {detail}"),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[derive(Default)]
        struct FakeDesktopBackend {
            mode: LoginMode,
            apply_change: bool,
            calls: Vec<&'static str>,
        }

        impl DesktopAutoLaunchBackend for FakeDesktopBackend {
            fn mode(&self) -> Result<LoginMode, AppError> {
                Ok(self.mode)
            }
            fn enable(&mut self, mode: LoginMode, already_enabled: bool) -> Result<(), AppError> {
                self.calls
                    .push(if already_enabled { "update" } else { "enable" });
                if self.apply_change {
                    self.mode = mode;
                }
                Ok(())
            }
            fn disable(&mut self) -> Result<(), AppError> {
                self.calls.push("disable");
                if self.apply_change {
                    self.mode = LoginMode::Disabled;
                }
                Ok(())
            }
        }

        #[test]
        fn desktop_login_item_is_idempotent_and_verifies_state() {
            let mut backend = FakeDesktopBackend {
                mode: LoginMode::Disabled,
                apply_change: true,
                calls: Vec::new(),
            };
            set_desktop_registration(&mut backend, LoginMode::Disabled).unwrap();
            set_desktop_registration(&mut backend, LoginMode::Window).unwrap();
            set_desktop_registration(&mut backend, LoginMode::Window).unwrap();
            set_desktop_registration(&mut backend, LoginMode::Tray).unwrap();
            assert_eq!(backend.mode, LoginMode::Tray);
            set_desktop_registration(&mut backend, LoginMode::Tray).unwrap();
            set_desktop_registration(&mut backend, LoginMode::Window).unwrap();
            set_desktop_registration(&mut backend, LoginMode::Disabled).unwrap();
            assert_eq!(backend.calls, ["enable", "update", "update", "disable"]);

            backend.apply_change = false;
            assert!(set_desktop_registration(&mut backend, LoginMode::Window).is_err());
            backend.mode = LoginMode::Window;
            assert!(set_desktop_registration(&mut backend, LoginMode::Tray).is_err());
        }

        #[test]
        fn autostart_paths_with_spaces_are_quoted_for_windows_and_linux() {
            assert_eq!(
                quote_windows_autostart_path(r"C:\Program Files\Verge\verge-gpui.exe").unwrap(),
                r#""C:\Program Files\Verge\verge-gpui.exe""#
            );
            assert_eq!(
                quote_windows_autostart_path(r"C:\Verge\verge-gpui.exe").unwrap(),
                r"C:\Verge\verge-gpui.exe"
            );
            assert_eq!(
                quote_xdg_exec_path("/opt/My Verge/verge-gpui").unwrap(),
                "\"/opt/My Verge/verge-gpui\""
            );
            assert_eq!(
                quote_xdg_exec_path("/opt/verge/verge-gpui").unwrap(),
                "/opt/verge/verge-gpui"
            );
        }
        #[test]
        fn windows_login_mode_roundtrips_and_respects_startup_overrides() {
            for path in [
                r"C:\Verge\verge-gpui.exe",
                r"C:\Program Files\Verge\verge-gpui.exe",
            ] {
                let exe = std::path::Path::new(path);
                for mode in [LoginMode::Window, LoginMode::Tray] {
                    let command = windows_run_command(path, mode).unwrap();
                    assert_eq!(windows_autostart_mode(Some(&command), None, exe), mode);
                    assert_eq!(
                        windows_autostart_mode(Some(&command), Some(&[3]), exe),
                        LoginMode::Disabled
                    );
                }
            }
            assert_eq!(
                windows_run_command(r"C:\Program Files\Verge\verge-gpui.exe", LoginMode::Tray)
                    .unwrap(),
                r#""C:\Program Files\Verge\verge-gpui.exe" --daemon"#
            );
        }

        #[test]
        fn windows_autostart_status_validates_exe_path_and_startup_approved_flags() {
            fn evaluate_windows_autostart_status(
                entry: Option<&str>,
                approved: Option<&[u8]>,
                exe: &std::path::Path,
            ) -> bool {
                windows_autostart_mode(entry, approved, exe).enabled()
            }
            let current = std::path::Path::new(r"C:\Program Files\Verge\verge-gpui.exe");
            let enabled_zero_ts = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let enabled_alt = [0x06, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
            let disabled_with_ts = [0x03, 0, 0, 0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80];
            let disabled_zero_ts = [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let disabled_alt = [0x07, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

            // Missing Run entry is always disabled.
            assert!(!evaluate_windows_autostart_status(None, None, current));
            assert!(!evaluate_windows_autostart_status(
                None,
                Some(&enabled_zero_ts),
                current
            ));

            // Matching quoted path (including trailing space from auto-launch 0.6) and case-insensitive match.
            assert!(evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe" "#),
                None,
                current
            ));
            assert!(evaluate_windows_autostart_status(
                Some(r#""c:\program files\verge\verge-gpui.exe" --daemon"#),
                Some(&enabled_zero_ts),
                current
            ));
            assert!(evaluate_windows_autostart_status(
                Some(r"C:\Program Files\Verge\verge-gpui.exe"),
                Some(&enabled_alt),
                current
            ));
            assert!(evaluate_windows_autostart_status(
                Some(r#""\\?\C:\Program Files\Verge\verge-gpui.exe""#),
                Some(&[]),
                current
            ));

            // Task Manager / Windows Settings StartupApproved disabled overrides must report false,
            // even when bytes 4..12 are all zeros.
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe""#),
                Some(&disabled_with_ts),
                current
            ));
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe""#),
                Some(&disabled_zero_ts),
                current
            ));
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe""#),
                Some(&disabled_alt),
                current
            ));

            // Stale path from a moved portable folder or unrelated subcommand must report false.
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\OldVerge\verge-gpui.exe""#),
                Some(&enabled_zero_ts),
                current
            ));
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe" --proxy-watch foo bar"#),
                Some(&enabled_zero_ts),
                current
            ));
            assert!(!evaluate_windows_autostart_status(
                Some(r#""C:\Program Files\Verge\verge-gpui.exe"#),
                None,
                current
            ));
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use desktop::AutoLaunchLoginItem;
