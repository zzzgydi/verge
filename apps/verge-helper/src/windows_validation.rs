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

/// Strip Windows verbatim path prefixes (`\\?\` / `\\?\UNC\`) when safe so
/// Go/Mihomo bbolt (`cache.db`) and SCM service command lines receive clean paths.
pub fn strip_windows_verbatim_prefix(raw: &str) -> String {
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

/// Split an absolute Windows path (regular or `\\?\` verbatim) into normalized
/// lowercase components `(root, segments)` for strict component-boundary matching.
/// Returns `None` for relative paths or paths containing traversal segments.
fn split_windows_absolute_components(raw: &str) -> Option<(String, Vec<String>)> {
    let cleaned = strip_windows_verbatim_prefix(raw.trim());
    let rest = if let Some(unc) = cleaned.strip_prefix(r"\\?\UNC\") {
        let mut parts = unc.split(['\\', '/']).filter(|s| !s.is_empty());
        let server = parts.next()?.to_ascii_lowercase();
        let share = parts.next()?.to_ascii_lowercase();
        let mut segs = Vec::new();
        for seg in parts {
            if seg == "." || seg == ".." {
                return None;
            }
            segs.push(seg.to_ascii_lowercase());
        }
        return Some((format!("unc:{server}/{share}"), segs));
    } else if let Some(unc) = cleaned.strip_prefix(r"\\") {
        let mut parts = unc.split(['\\', '/']).filter(|s| !s.is_empty());
        let server = parts.next()?.to_ascii_lowercase();
        let share = parts.next()?.to_ascii_lowercase();
        let mut segs = Vec::new();
        for seg in parts {
            if seg == "." || seg == ".." {
                return None;
            }
            segs.push(seg.to_ascii_lowercase());
        }
        return Some((format!("unc:{server}/{share}"), segs));
    } else {
        cleaned.strip_prefix(r"\\?\").unwrap_or(&cleaned)
    };

    let bytes = rest.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return None;
    }
    let drive = (bytes[0] as char).to_ascii_lowercase();
    let mut segs = Vec::new();
    for seg in rest[3..].split(['\\', '/']).filter(|s| !s.is_empty()) {
        if seg == "." || seg == ".." {
            return None;
        }
        segs.push(seg.to_ascii_lowercase());
    }
    Some((format!("drive:{drive}:"), segs))
}

/// Validate and normalize `--data-dir` for Windows helper install/service startup.
/// Rejects control chars, quotes, traversal, relative paths, and bare drive/share roots,
/// and strips trailing path separators so SCM `"..."` quoting never ends with `\"`.
pub fn validate_windows_data_dir_arg(raw: &str) -> Result<String, &'static str> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control() || c == '"') {
        return Err("--data-dir must be a safe absolute path");
    }
    let cleaned = strip_windows_verbatim_prefix(raw.trim());
    let trimmed = cleaned.trim_end_matches(['\\', '/']);
    let Some((_, segments)) = split_windows_absolute_components(trimmed) else {
        return Err("--data-dir must be a safe absolute path without traversal");
    };
    if segments.is_empty() {
        return Err("--data-dir must not be a drive or share root");
    }
    Ok(trimmed.to_owned())
}

/// Strict component-wise containment check on canonicalized Windows paths.
/// Case-insensitive on Windows path components and immune to string-prefix
/// collisions such as `C:\Users\verge\Verge2` vs `C:\Users\verge\Verge`.
pub fn windows_canonical_path_within(candidate: &str, allowed_root: &str) -> bool {
    let Some((cand_root, cand_segs)) = split_windows_absolute_components(candidate) else {
        return false;
    };
    let Some((allow_root, allow_segs)) = split_windows_absolute_components(allowed_root) else {
        return false;
    };
    if allow_segs.is_empty() || cand_root != allow_root || cand_segs.len() < allow_segs.len() {
        return false;
    }
    cand_segs[..allow_segs.len()] == allow_segs[..]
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
                r"C:\Users\demo\Verge\runtime\mihomo",
                r"C:\Users\demo\Verge\runtime\runtime-config.yaml",
            )
            .is_ok()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Windows\System32\cmd.exe",
                r"C:\Users\demo\Verge\runtime\mihomo",
                r"C:\Users\demo\Verge\runtime\runtime-config.yaml",
            )
            .is_err()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Program Files\Verge\..\verge-mihomo.exe",
                r"C:\Users\demo\Verge\runtime\mihomo",
                r"C:\Users\demo\Verge\runtime\runtime-config.yaml",
            )
            .is_err()
        );
        assert!(
            validate_core_launch_paths(
                r"C:\Program Files\Verge\sidecar\verge-mihomo.exe",
                r"C:\Users\demo\Verge\runtime\mihomo",
                r"C:\Users\demo\Verge\runtime\payload.exe",
            )
            .is_err()
        );
    }

    #[test]
    fn validates_windows_data_dir_and_rejects_roots_and_traversal() {
        assert_eq!(
            validate_windows_data_dir_arg(r"C:\Users\verge\Library\Application Support\Verge\"),
            Ok(r"C:\Users\verge\Library\Application Support\Verge".into())
        );
        assert_eq!(
            validate_windows_data_dir_arg(r"\\?\C:\Users\verge\Verge"),
            Ok(r"C:\Users\verge\Verge".into())
        );
        for bad in [
            "",
            r"C:\",
            r"C:/",
            r"relative\Verge",
            r"C:\Users\verge\..\other",
            r#"C:\Users\verge\"bad"#,
            "C:\\Users\\verge\\bad\nline",
            r"\\server\share",
        ] {
            assert!(
                validate_windows_data_dir_arg(bad).is_err(),
                "expected --data-dir rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn canonical_path_containment_allows_children_and_rejects_out_of_bounds_paths() {
        let allowed = r"\\?\C:\Users\verge\Library\Application Support\Verge";
        // Valid authorized children (verbatim, plain, mixed slashes, different drive casing).
        for ok in [
            r"\\?\C:\Users\verge\Library\Application Support\Verge\runtime\mihomo",
            r"C:\Users\verge\Library\Application Support\Verge\runtime\runtime-config.yaml",
            r"c:\users\verge\library\application support\verge/runtime/runtime-config.yaml",
        ] {
            assert!(
                windows_canonical_path_within(ok, allowed),
                "expected authorized child path {ok:?} to be allowed"
            );
        }
        // Out-of-bounds: sibling prefix collision, preview dir mismatch, different drive,
        // traversal, parent dir, and bare drive root as allowed_root.
        for bad in [
            r"\\?\C:\Users\verge\Library\Application Support\Verge2\runtime\mihomo",
            r"\\?\C:\Users\verge\Library\Application Support\Verge-evil\runtime\mihomo",
            r"\\?\C:\Users\verge\AppData\Local\VergePreview\d92b349\data\runtime\mihomo",
            r"\\?\D:\Users\verge\Library\Application Support\Verge\runtime\mihomo",
            r"\\?\C:\Users\verge\Library\Application Support",
            r"\\?\C:\Users\verge\Library\Application Support\Verge\..\other\runtime\mihomo",
            r"C:\Temp\evil.yaml",
        ] {
            assert!(
                !windows_canonical_path_within(bad, allowed),
                "expected out-of-bounds path {bad:?} to be rejected"
            );
        }
        assert!(
            !windows_canonical_path_within(r"C:\Users\verge\Verge\runtime\mihomo", r"C:\"),
            "bare drive root must never authorize arbitrary paths"
        );
        assert!(
            !windows_canonical_path_within(
                r"C:\Users\runneradmin\AppData\Local\Temp\Verge\runtime\mihomo",
                r"C:\Users\RUNNER~1\AppData\Local\Temp\Verge",
            ),
            "uncanonicalized 8.3 aliases must not match lexically; callers must canonicalize both paths"
        );
    }
}
