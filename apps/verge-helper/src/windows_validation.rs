//! Pure validation helpers shared by the Windows privileged helper service
//! and tested across all host platforms.

/// Validate a Windows security identifier (SID) string such as
/// `S-1-5-21-3623811015-3361044348-30300820-1013` before embedding it into an
/// SDDL access control string.
pub fn validate_windows_sid(sid: &str) -> Result<&str, &'static str> {
    if !(8..=128).contains(&sid.len()) {
        return Err("invalid Windows SID length");
    }
    if !sid.starts_with("S-1-") {
        return Err("Windows SID must start with S-1-");
    }
    let parts: Vec<&str> = sid[2..].split('-').collect();
    if parts.len() < 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Windows SID contains invalid components");
    }
    Ok(sid)
}

/// Validate a 64-character lowercase/uppercase SHA-256 hex digest.
pub fn normalize_sha256_hex(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() != 64
        || !trimmed
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("SHA-256 digest must be 64 hexadecimal characters");
    }
    Ok(trimmed)
}

/// Protected SDDL for `%ProgramData%\Verge` and `%ProgramData%\Verge\helper`:
/// - Owner: Built-in Administrators (`BA`)
/// - Group: LocalSystem (`SY`)
/// - Protected DACL (`D:P`, disables inheritance and replaces any pre-existing ACEs)
/// - `SY` (SYSTEM): Full Control (`FA`)
/// - `BA` (Administrators): Full Control (`FA`)
/// - `AU` (Authenticated Users): Read & Execute (`0x1200a9`)
pub const HELPER_DIR_SDDL: &str =
    "O:BAG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;AU)";

/// Build an SDDL security descriptor restricting the helper Named Pipe to
/// LocalSystem (SY), Administrators (BA), and the installing user SID with
/// read/write client access ONLY (0x0012019b = FILE_GENERIC_READ | FILE_GENERIC_WRITE
/// minus FILE_CREATE_PIPE_INSTANCE).
pub fn build_pipe_sddl(user_sid: &str) -> Result<String, &'static str> {
    let sid = validate_windows_sid(user_sid)?;
    Ok(format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0012019b;;;{sid})"))
}

/// Validate syntactic safety of Mihomo runtime arguments passed via `StartCore`.
/// The Windows service always ignores the caller-supplied binary path in favor
/// of its own LocalSystem-protected verified copy, while still validating the
/// working directory and YAML configuration path.
pub fn validate_core_launch_paths(
    binary: &str,
    working_dir: &str,
    config_path: &str,
) -> Result<(), &'static str> {
    for value in [binary, working_dir, config_path] {
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err("core launch path must be non-empty without control characters");
        }
        if value.split(['\\', '/']).any(|seg| seg == "..") {
            return Err("core launch path must not contain parent traversal");
        }
    }
    let binary_name = binary
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .ok_or("core binary path missing file name")?;
    if !binary_name.eq_ignore_ascii_case("verge-mihomo.exe") {
        return Err("helper only launches verge-mihomo.exe");
    }
    let config_lower = config_path.to_ascii_lowercase();
    if !config_lower.ends_with(".yaml") && !config_lower.ends_with(".yml") {
        return Err("core config path must be a YAML file");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_windows_sids_and_builds_least_privilege_sddl() {
        let valid = "S-1-5-21-3623811015-3361044348-30300820-1013";
        assert_eq!(validate_windows_sid(valid), Ok(valid));
        let sddl = build_pipe_sddl(valid).unwrap();
        assert_eq!(
            sddl,
            format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0012019b;;;{valid})")
        );
        assert!(
            !sddl.contains("GRGW"),
            "client ACE must not grant FILE_CREATE_PIPE_INSTANCE via GW"
        );
        assert!(HELPER_DIR_SDDL.starts_with("O:BAG:SYD:P("));
        assert!(HELPER_DIR_SDDL.contains("(A;OICI;FA;;;SY)"));
        assert!(HELPER_DIR_SDDL.contains("(A;OICI;FA;;;BA)"));
        assert!(HELPER_DIR_SDDL.contains("(A;OICI;0x1200a9;;;AU)"));
        assert!(!HELPER_DIR_SDDL.contains("WD"));
        for bad in [
            "",
            "WD",
            "S-1-5-21-1)(A;;GA;;;WD",
            "S-2-5-21-1000",
            "S-1-5-",
            "S-1-5-abc",
        ] {
            assert!(
                validate_windows_sid(bad).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[test]
    fn validates_sha256_digests() {
        let upper = "A".repeat(64);
        assert_eq!(normalize_sha256_hex(&upper), Ok("a".repeat(64)));
        assert!(normalize_sha256_hex("short").is_err());
        assert!(normalize_sha256_hex(&"g".repeat(64)).is_err());
    }

    #[test]
    fn validates_core_launch_paths_strictly() {
        assert!(
            validate_core_launch_paths(
                r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
                r"C:\Users\demo\Verge\mihomo",
                r"C:\Users\demo\Verge\profiles\runtime-config.yaml",
            )
            .is_ok()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Windows\System32\cmd.exe",
                r"C:\Users\demo\Verge\mihomo",
                r"C:\Users\demo\Verge\profiles\runtime-config.yaml",
            )
            .is_err()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Program Files\Verge\..\verge-mihomo.exe",
                r"C:\Users\demo\Verge\mihomo",
                r"C:\Users\demo\Verge\profiles\runtime-config.yaml",
            )
            .is_err()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
                r"C:\Users\demo\Verge\mihomo",
                r"C:\Users\demo\Verge\profiles\payload.exe",
            )
            .is_err()
        );
    }
}
