use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::sidecar::tap_runtime_dir,
};

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use std::process::Command;

pub fn ca_cert_path(data_dir: &Path) -> PathBuf {
    tap_runtime_dir(data_dir).join("ca-cert.pem")
}

pub fn check_ca_trusted(cert_path: &Path) -> Option<bool> {
    if !cert_path.is_file() {
        return None;
    }
    check_ca_trusted_platform(cert_path)
}

#[cfg(target_os = "macos")]
fn check_ca_trusted_platform(cert_path: &Path) -> Option<bool> {
    let output = Command::new("security")
        .arg("verify-cert")
        .arg("-c")
        .arg(cert_path)
        .output()
        .ok()?;
    Some(output.status.success())
}

#[cfg(target_os = "windows")]
fn check_ca_trusted_platform(cert_path: &Path) -> Option<bool> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertFreeCertificateContext,
        CertOpenSystemStoreW,
    };

    let pem = fs::read_to_string(cert_path).ok()?;
    let expected_der = pem_cert_der_bytes(&pem)?;
    let store_name: Vec<u16> = std::ffi::OsStr::new("Root")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let store = CertOpenSystemStoreW(0, store_name.as_ptr());
        if store.is_null() {
            return None;
        }
        let mut found = false;
        let mut ctx = CertEnumCertificatesInStore(store, std::ptr::null());
        while !ctx.is_null() {
            let encoded =
                std::slice::from_raw_parts((*ctx).pbCertEncoded, (*ctx).cbCertEncoded as usize);
            if encoded == expected_der.as_slice() {
                found = true;
                CertFreeCertificateContext(ctx);
                break;
            }
            ctx = CertEnumCertificatesInStore(store, ctx);
        }
        CertCloseStore(store, 0);
        Some(found)
    }
}

#[cfg(target_os = "linux")]
const LINUX_CA_BUNDLE_PATHS: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
];

#[cfg(target_os = "linux")]
fn check_ca_trusted_platform(cert_path: &Path) -> Option<bool> {
    let expected_pem = fs::read_to_string(cert_path).ok()?;
    let expected_b64 = pem_cert_base64_body(&expected_pem)?;
    let mut bundle_checked = false;
    for bundle in LINUX_CA_BUNDLE_PATHS {
        if let Ok(content) = fs::read_to_string(bundle) {
            bundle_checked = true;
            if pem_bundle_contains_cert(&content, &expected_b64) {
                return Some(true);
            }
        }
    }
    if bundle_checked {
        return Some(false);
    }
    let expected_bytes = expected_pem.into_bytes();
    for anchor in LINUX_CA_ANCHOR_PATHS {
        if fs::read(anchor).is_ok_and(|bytes| bytes == expected_bytes) {
            return Some(true);
        }
    }
    Some(false)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn check_ca_trusted_platform(_cert_path: &Path) -> Option<bool> {
    None
}

pub fn install_and_trust_ca(cert_path: &Path) -> Result<bool, AppError> {
    if !cert_path.is_file() {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("CA certificate not found at {}", cert_path.display()),
        ));
    }
    install_and_trust_ca_platform(cert_path)
}

#[cfg(target_os = "macos")]
fn install_and_trust_ca_platform(cert_path: &Path) -> Result<bool, AppError> {
    let keychain = resolve_macos_login_keychain()?;
    let output = Command::new("security")
        .arg("add-trusted-cert")
        .arg("-r")
        .arg("trustRoot")
        .arg("-k")
        .arg(&keychain)
        .arg(cert_path)
        .output()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to invoke macOS security tool: {error}"),
            )
        })?;

    if output.status.success() {
        return Ok(true);
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let lower = stderr.to_ascii_lowercase();
    let code = if lower.contains("canceled")
        || lower.contains("cancelled")
        || lower.contains("denied")
        || lower.contains("authorization")
    {
        ErrorCode::PermissionDenied
    } else {
        ErrorCode::PlatformFailed
    };
    let message = if stderr.is_empty() {
        format!(
            "failed to install CA certificate into login keychain (exit status: {})",
            output.status
        )
    } else {
        format!("failed to install CA certificate into login keychain: {stderr}")
    };
    Err(AppError::new(code, message))
}

#[cfg(target_os = "macos")]
fn resolve_macos_login_keychain() -> Result<PathBuf, AppError> {
    let home = std::env::var_os("HOME").ok_or_else(|| {
        AppError::new(
            ErrorCode::PlatformFailed,
            "HOME environment variable is not set",
        )
    })?;
    let keychains_dir = PathBuf::from(home).join("Library").join("Keychains");
    let modern = keychains_dir.join("login.keychain-db");
    if modern.is_file() {
        return Ok(modern);
    }
    let legacy = keychains_dir.join("login.keychain");
    if legacy.is_file() {
        return Ok(legacy);
    }
    Ok(modern)
}

#[cfg(target_os = "windows")]
fn install_and_trust_ca_platform(cert_path: &Path) -> Result<bool, AppError> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = Command::new("certutil")
        .args(["-user", "-addstore", "Root"])
        .arg(cert_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to invoke Windows certutil: {error}"),
            )
        })?;
    if output.status.success() {
        return Ok(true);
    }
    let detail = format!(
        "{} {}",
        String::from_utf8_lossy(&output.stdout).trim(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let lower = detail.to_ascii_lowercase();
    let code = if lower.contains("cancel") || lower.contains("denied") {
        ErrorCode::PermissionDenied
    } else {
        ErrorCode::PlatformFailed
    };
    Err(AppError::new(
        code,
        format!("failed to install CA certificate into Windows CurrentUser Root store: {detail}"),
    ))
}

#[cfg(target_os = "linux")]
const LINUX_CA_ANCHOR_PATHS: &[&str] = &[
    "/usr/local/share/ca-certificates/verge-tap-ca.crt",
    "/etc/pki/ca-trust/source/anchors/verge-tap-ca.crt",
    "/etc/ca-certificates/trust-source/anchors/verge-tap-ca.crt",
];

#[cfg(target_os = "linux")]
fn install_and_trust_ca_platform(cert_path: &Path) -> Result<bool, AppError> {
    let (target, update_cmd) = if Path::new("/usr/sbin/update-ca-certificates").exists()
        || Path::new("/usr/bin/update-ca-certificates").exists()
    {
        (
            "/usr/local/share/ca-certificates/verge-tap-ca.crt",
            "update-ca-certificates",
        )
    } else if Path::new("/usr/bin/update-ca-trust").exists()
        || Path::new("/usr/sbin/update-ca-trust").exists()
    {
        let dir = if Path::new("/etc/pki/ca-trust/source/anchors").exists() {
            "/etc/pki/ca-trust/source/anchors/verge-tap-ca.crt"
        } else {
            "/etc/ca-certificates/trust-source/anchors/verge-tap-ca.crt"
        };
        (dir, "update-ca-trust extract")
    } else {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "No supported Linux CA trust updater found (expected update-ca-certificates or update-ca-trust); export ca-cert.pem manually.",
        ));
    };

    let src_q = crate::platform::shell_quote(cert_path)?;
    let dst_q = crate::platform::shell_quote(Path::new(target))?;
    let bak_q = crate::platform::shell_quote(Path::new(&format!("{target}.verge-bak")))?;
    let script = format!(
        "if [ -f {dst_q} ]; then cp -p {dst_q} {bak_q}; fi &&          install -m 644 {src_q} {dst_q} &&          if {update_cmd}; then rm -f {bak_q}; else            if [ -f {bak_q} ]; then mv -f {bak_q} {dst_q}; else rm -f {dst_q}; fi; {update_cmd} >/dev/null 2>&1 || true; exit 1;          fi"
    );
    let output = Command::new("pkexec")
        .args(["/bin/sh", "-c", &script])
        .output()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to invoke pkexec for CA installation: {error}"),
            )
        })?;
    if output.status.success() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let lower = stderr.to_ascii_lowercase();
    let code = if output.status.code() == Some(126)
        || lower.contains("dismissed")
        || lower.contains("canceled")
        || lower.contains("cancelled")
        || lower.contains("not authorized")
    {
        ErrorCode::PermissionDenied
    } else {
        ErrorCode::PlatformFailed
    };
    Err(AppError::new(
        code,
        format!("failed to install CA certificate into Linux system trust store: {stderr}"),
    ))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn install_and_trust_ca_platform(_cert_path: &Path) -> Result<bool, AppError> {
    Err(AppError::new(
        ErrorCode::PlatformFailed,
        "Automatic CA trust installation is not supported on this platform; export ca-cert.pem and import it into your OS or browser trust store.",
    ))
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn pem_cert_base64_body(pem: &str) -> Option<String> {
    let mut in_cert = false;
    let mut b64 = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_cert = true;
            continue;
        }
        if trimmed == "-----END CERTIFICATE-----" {
            break;
        }
        if in_cert {
            b64.push_str(trimmed);
        }
    }
    (!b64.is_empty()).then_some(b64)
}

#[cfg(any(target_os = "linux", test))]
fn pem_bundle_contains_cert(bundle_pem: &str, expected_b64: &str) -> bool {
    let mut in_cert = false;
    let mut current = String::new();
    for line in bundle_pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_cert = true;
            current.clear();
            continue;
        }
        if trimmed == "-----END CERTIFICATE-----" {
            if in_cert && current == expected_b64 {
                return true;
            }
            in_cert = false;
            current.clear();
            continue;
        }
        if in_cert {
            current.push_str(trimmed);
        }
    }
    false
}

#[cfg(any(target_os = "windows", test))]
fn pem_cert_der_bytes(pem: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;

    let b64 = pem_cert_base64_body(pem)?;
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

pub fn export_ca_pem(cert_path: &Path, destination: &Path) -> Result<PathBuf, AppError> {
    if !cert_path.is_file() {
        return Err(AppError::new(
            ErrorCode::NotFound,
            format!("CA certificate not found at {}", cert_path.display()),
        ));
    }
    if destination.as_os_str().is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "export destination path must not be empty",
        ));
    }

    let bytes = fs::read(cert_path).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to read CA certificate {}: {error}",
                cert_path.display()
            ),
        )
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "CA certificate is not valid UTF-8 PEM",
        )
    })?;
    if !text.contains("-----BEGIN CERTIFICATE-----") {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "CA certificate does not contain a PEM certificate block",
        ));
    }

    let target = if destination.is_dir() {
        destination.join("ca-cert.pem")
    } else {
        destination.to_path_buf()
    };
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to create export directory {}: {error}",
                    parent.display()
                ),
            )
        })?;
    }

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ca-cert.pem");
    let temporary =
        target.with_file_name(format!(".{file_name}.tmp.{}.{nonce}", std::process::id()));

    fs::write(&temporary, &bytes).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to write temporary CA export {}: {error}",
                temporary.display()
            ),
        )
    })?;

    #[cfg(windows)]
    if target.exists() {
        let _ = fs::remove_file(&target);
    }

    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to finalize CA export {}: {error}", target.display()),
        ));
    }

    Ok(target)
}

#[cfg(test)]
mod cert_platform_tests {
    use super::{pem_bundle_contains_cert, pem_cert_base64_body, pem_cert_der_bytes};

    #[test]
    fn extracts_der_bytes_and_matches_linux_trust_bundle_entries() {
        let pem = "-----BEGIN CERTIFICATE-----\nAQ\nID\n-----END CERTIFICATE-----\n";
        assert_eq!(pem_cert_der_bytes(pem).unwrap(), vec![1, 2, 3]);
        assert!(pem_cert_der_bytes("not a pem").is_none());

        let body = pem_cert_base64_body(pem).unwrap();
        let bundle = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n\
                      -----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n";
        assert!(pem_bundle_contains_cert(bundle, &body));
        assert!(!pem_bundle_contains_cert(
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
            &body
        ));
    }
}
