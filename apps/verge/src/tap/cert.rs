use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    domain::{AppError, ErrorCode},
    tap::sidecar::tap_data_dir,
};

#[cfg(target_os = "macos")]
use std::process::Command;

pub fn ca_cert_path(data_dir: &Path) -> PathBuf {
    tap_data_dir(data_dir).join("ca-cert.pem")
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

#[cfg(not(target_os = "macos"))]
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

#[cfg(not(target_os = "macos"))]
fn install_and_trust_ca_platform(_cert_path: &Path) -> Result<bool, AppError> {
    Err(AppError::new(
        ErrorCode::PlatformFailed,
        "Automatic CA trust installation is only supported on macOS; export ca-cert.pem and import it into your OS or browser trust store.",
    ))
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
