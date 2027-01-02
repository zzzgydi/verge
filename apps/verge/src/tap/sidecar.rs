use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    domain::{AppError, AppUpdateStatus, ErrorCode},
    tap::types::{TapCaptureConfig, TapDiagnosticsCapability, TapLogEntry, TapReadyMessage},
};

#[cfg(windows)]
pub const TAPD_BINARY_NAME: &str = "verge-tapd.exe";
#[cfg(not(windows))]
pub const TAPD_BINARY_NAME: &str = "verge-tapd";

pub const TAP_GITHUB_URL: &str = "https://github.com/zzzgydi/verge-tap";
pub const TAP_RELEASE_API_URL: &str =
    "https://api.github.com/repos/zzzgydi/verge-tap/releases/latest";
const TAP_RELEASE_DOWNLOAD_PREFIX: &str = "https://github.com/zzzgydi/verge-tap/releases/download/";
const TAP_VERSION_TIMEOUT: Duration = Duration::from_secs(2);
const TAP_RELEASE_METADATA_TIMEOUT: Duration = Duration::from_secs(15);
const TAP_RELEASE_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(180);
const TAP_RELEASE_MAX_METADATA_BYTES: u64 = 1024 * 1024;
const TAP_RELEASE_MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;
const TAP_VERSION_CACHE_LIMIT: usize = 64;
const TAP_RELEASE_ALLOWED_HOSTS: [&str; 4] = [
    "api.github.com",
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];

const READY_TIMEOUT: Duration = Duration::from_secs(10);
// tapd drains WebSockets (2s) before shutting down its API (6s) and store.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_STDERR_BYTES: usize = 16 * 1024;
const MAX_TAP_LOG_LINES: usize = 1000;
const MAX_TAP_PENDING_LINE_BYTES: usize = 8 * 1024;

pub const MOCK_DIRNAME: &str = "mock";

/// Authoritative MitM rewrite/breakpoint config directory (`<data_dir>/config/tap`).
pub fn tap_config_dir(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).tap_config_dir()
}

/// Authoritative MitM ruleset file (`<data_dir>/config/tap/rules.json`).
pub fn tap_config_rules_path(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).tap_rules_file()
}

/// Authoritative MitM local mock response body directory (`<data_dir>/config/tap/mock`).
pub fn tap_config_mock_dir(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).tap_mock_dir()
}

/// Sidecar `--data-dir` runtime directory (`<data_dir>/runtime/tap`).
pub fn tap_runtime_dir(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).tap_runtime_dir()
}

/// Compatibility alias returning the sidecar runtime directory (`<data_dir>/runtime/tap`).
pub fn tap_data_dir(data_dir: &Path) -> PathBuf {
    tap_runtime_dir(data_dir)
}

/// Managed sidecar binary path (`<data_dir>/runtime/bin/verge-tapd[.exe]`).
pub fn managed_tapd_path(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir)
        .bin_dir()
        .join(TAPD_BINARY_NAME)
}

/// Update staging root (`<data_dir>/runtime/updates`).
pub fn tap_updates_dir(data_dir: &Path) -> PathBuf {
    crate::config::DataPaths::new(data_dir).updates_dir()
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TapBinaryCacheKey {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

fn tap_binary_cache_key(binary_path: &Path) -> Option<TapBinaryCacheKey> {
    let metadata = fs::metadata(binary_path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(TapBinaryCacheKey {
        path: binary_path.to_path_buf(),
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

fn tap_version_cache() -> &'static Mutex<HashMap<TapBinaryCacheKey, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<TapBinaryCacheKey, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn tap_diagnostics_capability_cache()
-> &'static Mutex<HashMap<TapBinaryCacheKey, TapDiagnosticsCapability>> {
    static CACHE: OnceLock<Mutex<HashMap<TapBinaryCacheKey, TapDiagnosticsCapability>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Probe `verge-tapd --version` and cache by `(path, mtime, size)` so repeated status polls stay zero-cost.
pub fn tap_version(binary_path: &Path) -> Option<String> {
    let key = tap_binary_cache_key(binary_path)?;
    if let Ok(guard) = tap_version_cache().lock()
        && let Some(cached) = guard.get(&key)
    {
        return cached.clone();
    }
    let probed = probe_tap_version(binary_path);
    if let Ok(mut guard) = tap_version_cache().lock() {
        if guard.len() >= TAP_VERSION_CACHE_LIMIT {
            guard.clear();
        }
        guard.insert(key, probed.clone());
    }
    probed
}

/// Look up the last observed `status.diagnostics` capability for `binary_path`,
/// keyed by `(path, mtime, size)`. Never spawns `verge-tapd` or guesses from `--version`.
pub fn tap_diagnostics_capability(binary_path: &Path) -> TapDiagnosticsCapability {
    let Some(key) = tap_binary_cache_key(binary_path) else {
        return TapDiagnosticsCapability::Unknown;
    };
    tap_diagnostics_capability_cache()
        .lock()
        .ok()
        .and_then(|guard| guard.get(&key).copied())
        .unwrap_or(TapDiagnosticsCapability::Unknown)
}

/// Record `status.diagnostics` observed from a live `verge-tapd` `/api/status` response
/// for `binary_path`, keyed by `(path, mtime, size)`.
pub fn record_tap_diagnostics_capability(
    binary_path: &Path,
    diagnostics: bool,
) -> TapDiagnosticsCapability {
    let capability = TapDiagnosticsCapability::from_status_flag(diagnostics);
    if let Some(key) = tap_binary_cache_key(binary_path)
        && let Ok(mut guard) = tap_diagnostics_capability_cache().lock()
    {
        if guard.len() >= TAP_VERSION_CACHE_LIMIT {
            guard.clear();
        }
        guard.insert(key, capability);
    }
    capability
}

/// Drop cached version and diagnostics capability entries for `binary_path`.
pub fn invalidate_tap_binary_cache(binary_path: &Path) {
    if let Ok(mut guard) = tap_version_cache().lock() {
        guard.retain(|key, _| key.path != binary_path);
    }
    if let Ok(mut guard) = tap_diagnostics_capability_cache().lock() {
        guard.retain(|key, _| key.path != binary_path);
    }
}

fn probe_tap_version(binary_path: &Path) -> Option<String> {
    let mut command = Command::new(binary_path);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + TAP_VERSION_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                break;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            Ok(None) | Err(_) => {
                kill_and_reap(&mut child);
                return None;
            }
        }
    }
    let mut stdout = String::new();
    if let Some(reader) = child.stdout.take() {
        let _ = reader.take(4096).read_to_string(&mut stdout);
    }
    if let Some(parsed) = parse_tap_version_output(&stdout) {
        return Some(parsed);
    }
    let mut stderr = String::new();
    if let Some(reader) = child.stderr.take() {
        let _ = reader.take(4096).read_to_string(&mut stderr);
    }
    parse_tap_version_output(&stderr)
}

pub(crate) fn parse_tap_version_output(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    let tokens: Vec<&str> = line.split_whitespace().collect();
    for token in &tokens {
        let cleaned =
            token.trim_matches(|ch: char| matches!(ch, ',' | ';' | '(' | ')' | '[' | ']'));
        let candidate = cleaned.strip_prefix(['v', 'V']).unwrap_or(cleaned);
        if candidate.starts_with(|ch: char| ch.is_ascii_digit()) && candidate.contains('.') {
            return Some(candidate.to_owned());
        }
    }
    if tokens.len() >= 2 && tokens[0].to_ascii_lowercase().contains("tap") {
        let second = tokens[1]
            .trim_matches(|ch: char| matches!(ch, ',' | ';' | '(' | ')' | '[' | ']'))
            .strip_prefix(['v', 'V'])
            .unwrap_or(tokens[1]);
        if !second.is_empty() {
            return Some(second.chars().take(64).collect());
        }
    }
    let trimmed = line.strip_prefix(['v', 'V']).unwrap_or(line).trim();
    (!trimmed.is_empty()).then(|| trimmed.chars().take(64).collect())
}

#[derive(Debug)]
pub enum TapCoreDownloadOutcome {
    NoReleasePublished,
    AlreadyUpToDate {
        current_version: Option<String>,
        latest_version: String,
    },
    Downloaded {
        latest_version: String,
        staged_binary: PathBuf,
        staging_dir: PathBuf,
    },
}

#[derive(Deserialize)]
struct TapReleaseJson {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<TapReleaseAssetJson>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
struct TapReleaseAssetJson {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TapReleaseTarget {
    latest_version: String,
    release_notes: Option<String>,
    asset: TapReleaseAssetJson,
    checksum_asset: Option<TapReleaseAssetJson>,
}

trait TapReleaseTransport {
    /// Fetch latest release JSON metadata; returns `Ok(None)` on HTTP 404.
    fn fetch_release_metadata(&mut self, url: &str) -> Result<Option<Vec<u8>>, AppError>;

    /// Download a release asset or checksum file.
    fn download_bytes(
        &mut self,
        url: &str,
        max_bytes: u64,
        label: &str,
    ) -> Result<Vec<u8>, AppError>;
}

#[derive(Default)]
struct HttpTapReleaseTransport {
    download_client: Option<reqwest::blocking::Client>,
}

impl TapReleaseTransport for HttpTapReleaseTransport {
    fn fetch_release_metadata(&mut self, url: &str) -> Result<Option<Vec<u8>>, AppError> {
        let meta_client = build_tap_http_client(TAP_RELEASE_METADATA_TIMEOUT)?;
        let response = meta_client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("failed to check Verge Tap releases: {error}"),
                )
            })?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = response.error_for_status().map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("GitHub release lookup for Verge Tap failed: {error}"),
            )
        })?;
        read_bounded_response(response, TAP_RELEASE_MAX_METADATA_BYTES, "release metadata")
            .map(Some)
    }

    fn download_bytes(
        &mut self,
        url: &str,
        max_bytes: u64,
        label: &str,
    ) -> Result<Vec<u8>, AppError> {
        if self.download_client.is_none() {
            self.download_client = Some(build_tap_http_client(TAP_RELEASE_DOWNLOAD_TIMEOUT)?);
        }
        let download_client = self
            .download_client
            .as_ref()
            .expect("download client initialized");
        let response = download_client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("failed to download {label}: {error}"),
                )
            })?;
        read_bounded_response(response, max_bytes, label)
    }
}

fn build_tap_http_client(timeout: Duration) -> Result<reqwest::blocking::Client, AppError> {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many redirects while downloading verge-tapd");
            }
            let url = attempt.url();
            if url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| TAP_RELEASE_ALLOWED_HOSTS.contains(&host))
                && url.username().is_empty()
                && url.password().is_none()
            {
                attempt.follow()
            } else {
                attempt.error("verge-tapd redirect left the HTTPS host allowlist")
            }
        }))
        .user_agent("Verge/0.1 tap-updater")
        .build()
        .map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed to initialize HTTP client for Verge Tap update: {error}"),
            )
        })
}

fn read_bounded_response(
    response: reqwest::blocking::Response,
    max_bytes: u64,
    label: &str,
) -> Result<Vec<u8>, AppError> {
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("{label} exceeds maximum allowed size ({max_bytes} bytes)"),
        ));
    }
    let mut bytes = Vec::new();
    response
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed reading {label}: {error}"),
            )
        })?;
    if (bytes.len() as u64) > max_bytes {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("{label} exceeds maximum allowed size ({max_bytes} bytes)"),
        ));
    }
    Ok(bytes)
}

fn normalize_tap_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix(['v', 'V']) {
        if rest.is_empty() {
            return None;
        }
        if rest.starts_with(|ch: char| ch.is_ascii_digit()) {
            return Some(rest.to_owned());
        }
    }
    Some(trimmed.to_owned())
}

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let raw = raw.trim();
    let trimmed = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub(crate) fn tap_version_is_up_to_date(current: Option<&str>, latest: &str) -> bool {
    let Some(current) = current.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    if let (Some(current_ver), Some(latest_ver)) =
        (parse_semver_tuple(current), parse_semver_tuple(latest))
    {
        return current_ver >= latest_ver;
    }
    let current_norm = current.strip_prefix(['v', 'V']).unwrap_or(current);
    let latest = latest.trim();
    let latest_norm = latest.strip_prefix(['v', 'V']).unwrap_or(latest);
    current_norm.eq_ignore_ascii_case(latest_norm)
}

fn is_checksum_or_metadata_asset(lower_name: &str) -> bool {
    lower_name.ends_with(".sha256")
        || lower_name.ends_with(".sha256sum")
        || lower_name.ends_with(".sha512")
        || lower_name.ends_with(".sig")
        || lower_name.ends_with(".asc")
        || lower_name.ends_with(".txt")
        || lower_name.ends_with(".json")
        || lower_name.ends_with(".sbom")
        || lower_name.contains("checksum")
        || lower_name.contains("sha256sums")
}

fn select_tap_release_asset<'a>(
    assets: &'a [TapReleaseAssetJson],
    target_os: &str,
    target_arch: &str,
) -> Option<&'a TapReleaseAssetJson> {
    let os_tokens: &[&str] = match target_os {
        "macos" => &["darwin", "macos", "osx"],
        "linux" => &["linux"],
        "windows" => &["windows", "win64", "win32", "win"],
        _ => return None,
    };
    let arch_tokens: &[&str] = match target_arch {
        "aarch64" => &["arm64", "aarch64"],
        "x86_64" => &["amd64", "x86_64", "x64"],
        _ => return None,
    };

    let mut best: Option<(u8, &'a TapReleaseAssetJson)> = None;
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        if is_checksum_or_metadata_asset(&lower) {
            continue;
        }
        if !lower.contains("verge-tap") && !lower.contains("tapd") {
            continue;
        }
        // Match whole OS tokens so "win" cannot select a higher-scoring Darwin tarball.
        if !lower
            .split(['-', '_', '.'])
            .any(|part| os_tokens.contains(&part))
        {
            continue;
        }
        if !arch_tokens.iter().any(|token| lower.contains(token)) {
            continue;
        }
        let mut score: u8 = 1;
        if lower.contains("verge-tapd") {
            score += 4;
        }
        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            score += 3;
        } else if lower.ends_with(".zip")
            || lower.ends_with(".gz")
            || (target_os == "windows" && lower.ends_with(".exe"))
        {
            score += 2;
        }
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, asset));
        }
    }
    best.map(|(_, asset)| asset)
}

fn find_checksum_asset<'a>(
    assets: &'a [TapReleaseAssetJson],
    asset_name: &str,
) -> Option<&'a TapReleaseAssetJson> {
    let sidecar_sha = format!("{asset_name}.sha256");
    let sidecar_sum = format!("{asset_name}.sha256sum");
    if let Some(found) = assets
        .iter()
        .find(|asset| asset.name == sidecar_sha || asset.name == sidecar_sum)
    {
        return Some(found);
    }
    assets.iter().find(|asset| {
        let lower = asset.name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "checksums.txt" | "sha256sums" | "sha256sums.txt" | "checksums.sha256"
        )
    })
}

pub(crate) fn parse_checksum_for_asset(text: &str, asset_name: &str) -> Result<String, AppError> {
    let is_hex64 = |candidate: &str| {
        candidate.len() == 64 && candidate.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let mut single_digest = None;
    let mut line_count = 0usize;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        line_count += 1;
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if !is_hex64(first) {
            continue;
        }
        let digest = first.to_ascii_lowercase();
        if let Some(rest) = parts.next() {
            let file = rest.trim_start_matches('*').trim_start_matches("./");
            let basename = file.rsplit('/').next().unwrap_or(file);
            if file == asset_name || basename == asset_name {
                return Ok(digest);
            }
        } else {
            single_digest = Some(digest);
        }
    }
    if line_count == 1
        && let Some(digest) = single_digest
    {
        return Ok(digest);
    }
    Err(AppError::new(
        ErrorCode::ValidationFailed,
        format!("checksum file does not contain a valid SHA-256 entry for {asset_name}"),
    ))
}

fn extract_binary_from_tar(tar_bytes: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut offset = 0usize;
    let mut pax_path: Option<String> = None;
    let mut gnu_long_name: Option<String> = None;
    while offset + 512 <= tar_bytes.len() {
        let header = &tar_bytes[offset..offset + 512];
        offset += 512;
        if header.iter().all(|&byte| byte == 0) {
            break;
        }
        let size_field = &header[124..136];
        let size_str = std::str::from_utf8(size_field)
            .unwrap_or("")
            .trim_matches(|ch: char| ch == '\0' || ch.is_ascii_whitespace());
        let size = usize::from_str_radix(size_str, 8).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "invalid tar entry size in verge-tapd archive",
            )
        })?;
        let data_end = offset.checked_add(size).ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "tar entry size overflow in verge-tapd archive",
            )
        })?;
        if data_end > tar_bytes.len() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "truncated tar archive in verge-tapd release",
            ));
        }
        let data = &tar_bytes[offset..data_end];
        let padded = (size + 511) & !511;
        offset = offset.saturating_add(padded);

        let typeflag = header[156];
        if typeflag == b'x' {
            pax_path = parse_pax_path(data);
            continue;
        }
        if typeflag == b'L' {
            let text = String::from_utf8_lossy(data)
                .trim_end_matches('\0')
                .to_owned();
            gnu_long_name = Some(text);
            continue;
        }

        let name = if let Some(long) = pax_path.take().or_else(|| gnu_long_name.take()) {
            long
        } else {
            let prefix_raw = header[345..500]
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or(&[]);
            let name_raw = header[0..100]
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or(&[]);
            let prefix = String::from_utf8_lossy(prefix_raw);
            let base = String::from_utf8_lossy(name_raw);
            if prefix.is_empty() {
                base.into_owned()
            } else {
                format!("{prefix}/{base}")
            }
        };

        if matches!(typeflag, 0 | b'0') {
            let file_name = Path::new(&name)
                .file_name()
                .and_then(|part| part.to_str())
                .unwrap_or("");
            if file_name == TAPD_BINARY_NAME || (!cfg!(windows) && file_name == "verge-tapd") {
                return Ok(data.to_vec());
            }
        }
    }
    Err(AppError::new(
        ErrorCode::NotFound,
        format!("release archive did not contain {TAPD_BINARY_NAME}"),
    ))
}

fn parse_pax_path(data: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(data).ok()?;
    for line in text.lines() {
        let (_, kv) = line.split_once(' ')?;
        if let Some(value) = kv.strip_prefix("path=") {
            return Some(value.to_owned());
        }
    }
    None
}

fn find_extracted_binary(root: &Path) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == TAPD_BINARY_NAME)
            {
                return Some(path);
            }
        }
    }
    None
}

fn extract_zip_archive(archive: &Path, destination: &Path) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(archive)
        .arg(destination)
        .status()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to invoke ditto to extract zip archive: {error}"),
            )
        })?;
    #[cfg(target_os = "linux")]
    let status = Command::new("unzip")
        .args(["-o", "-q"])
        .arg(archive)
        .arg("-d")
        .arg(destination)
        .status()
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to invoke unzip to extract zip archive: {error}"),
            )
        })?;
    #[cfg(target_os = "windows")]
    let status = {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(destination)
            .creation_flags(CREATE_NO_WINDOW)
            .status()
    }
    .map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to invoke tar to extract zip archive: {error}"),
        )
    })?;
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return Err(AppError::new(
        ErrorCode::PlatformFailed,
        "zip extraction is not supported on this platform",
    ));

    if status.success() {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorCode::ValidationFailed,
            "failed to extract verge-tapd zip archive",
        ))
    }
}

fn extract_tap_asset_to_staging(
    asset_name: &str,
    asset_bytes: &[u8],
    staging_dir: &Path,
) -> Result<PathBuf, AppError> {
    fs::create_dir_all(staging_dir).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!(
                "failed to create tap staging directory {}: {error}",
                staging_dir.display()
            ),
        )
    })?;
    let lower = asset_name.to_ascii_lowercase();
    let staged_binary = staging_dir.join(TAPD_BINARY_NAME);

    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let mut tar_bytes = Vec::new();
        GzDecoder::new(Cursor::new(asset_bytes))
            .take(TAP_RELEASE_MAX_ASSET_BYTES + 1)
            .read_to_end(&mut tar_bytes)
            .map_err(|error| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("failed to decompress verge-tapd tar.gz archive: {error}"),
                )
            })?;
        if (tar_bytes.len() as u64) > TAP_RELEASE_MAX_ASSET_BYTES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "decompressed verge-tapd archive exceeds size limit",
            ));
        }
        let binary_bytes = extract_binary_from_tar(&tar_bytes)?;
        fs::write(&staged_binary, &binary_bytes).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to write staged verge-tapd binary: {error}"),
            )
        })?;
    } else if lower.ends_with(".gz") {
        let mut binary_bytes = Vec::new();
        GzDecoder::new(Cursor::new(asset_bytes))
            .take(TAP_RELEASE_MAX_ASSET_BYTES + 1)
            .read_to_end(&mut binary_bytes)
            .map_err(|error| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("failed to decompress verge-tapd gzip archive: {error}"),
                )
            })?;
        if (binary_bytes.len() as u64) > TAP_RELEASE_MAX_ASSET_BYTES {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "decompressed verge-tapd binary exceeds size limit",
            ));
        }
        fs::write(&staged_binary, &binary_bytes).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to write staged verge-tapd binary: {error}"),
            )
        })?;
    } else if lower.ends_with(".zip") {
        let archive_path = staging_dir.join("archive.zip");
        let unpacked_dir = staging_dir.join("unpacked");
        fs::create_dir_all(&unpacked_dir).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to create zip unpack directory: {error}"),
            )
        })?;
        fs::write(&archive_path, asset_bytes).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to write downloaded zip archive: {error}"),
            )
        })?;
        extract_zip_archive(&archive_path, &unpacked_dir)?;
        let found = find_extracted_binary(&unpacked_dir).ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!("zip archive did not contain {TAPD_BINARY_NAME}"),
            )
        })?;
        fs::copy(&found, &staged_binary).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to copy extracted verge-tapd binary: {error}"),
            )
        })?;
    } else {
        fs::write(&staged_binary, asset_bytes).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to write downloaded verge-tapd binary: {error}"),
            )
        })?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged_binary, fs::Permissions::from_mode(0o755)).map_err(
            |error| {
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to mark staged verge-tapd executable: {error}"),
                )
            },
        )?;
    }

    Ok(staged_binary)
}

fn parse_tap_release_target(
    body: &[u8],
    target_os: &str,
    target_arch: &str,
) -> Result<Option<TapReleaseTarget>, AppError> {
    let release: TapReleaseJson = serde_json::from_slice(body).map_err(|error| {
        AppError::new(
            ErrorCode::CoreUnavailable,
            format!("failed to parse Verge Tap release response: {error}"),
        )
    })?;
    if release.draft || release.prerelease || release.tag_name.trim().is_empty() {
        return Ok(None);
    }
    let Some(latest_version) = normalize_tap_version(&release.tag_name) else {
        return Ok(None);
    };

    let asset = select_tap_release_asset(&release.assets, target_os, target_arch)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::NotFound,
                format!(
                    "Verge Tap release {} has no {} asset for {target_os}/{target_arch}",
                    release.tag_name, TAPD_BINARY_NAME
                ),
            )
        })?
        .clone();
    if !asset
        .browser_download_url
        .starts_with(TAP_RELEASE_DOWNLOAD_PREFIX)
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Verge Tap release asset URL is not on the official GitHub release host",
        ));
    }

    let checksum_asset = find_checksum_asset(&release.assets, &asset.name).cloned();
    let release_notes = release.body.filter(|text| !text.trim().is_empty());

    Ok(Some(TapReleaseTarget {
        latest_version,
        release_notes,
        asset,
        checksum_asset,
    }))
}

fn fetch_tap_release_target(
    transport: &mut impl TapReleaseTransport,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<TapReleaseTarget>, AppError> {
    let Some(body) = transport.fetch_release_metadata(TAP_RELEASE_API_URL)? else {
        return Ok(None);
    };
    parse_tap_release_target(&body, target_os, target_arch)
}

fn check_tap_core_update_with(
    transport: &mut impl TapReleaseTransport,
    current_version: Option<&str>,
    target_os: &str,
    target_arch: &str,
) -> Result<Option<AppUpdateStatus>, AppError> {
    let Some(target) = fetch_tap_release_target(transport, target_os, target_arch)? else {
        return Ok(None);
    };
    let update_available = !tap_version_is_up_to_date(current_version, &target.latest_version);
    Ok(Some(AppUpdateStatus {
        current_version: current_version.and_then(normalize_tap_version),
        latest_version: target.latest_version,
        update_available,
        asset_url: target.asset.browser_download_url,
        release_notes: target.release_notes,
    }))
}

/// Read-only check against GitHub Releases for `zzzgydi/verge-tap`.
/// Returns `Ok(None)` when no eligible release is published yet.
pub(crate) fn check_tap_core_update(
    current_version: Option<&str>,
) -> Result<Option<crate::domain::AppUpdateStatus>, AppError> {
    let mut transport = HttpTapReleaseTransport::default();
    check_tap_core_update_with(
        &mut transport,
        current_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

fn prepare_tap_core_update_with(
    transport: &mut impl TapReleaseTransport,
    data_dir: &Path,
    current_version: Option<&str>,
    expected_version: Option<&str>,
    target_os: &str,
    target_arch: &str,
) -> Result<TapCoreDownloadOutcome, AppError> {
    let Some(target) = fetch_tap_release_target(transport, target_os, target_arch)? else {
        return Ok(TapCoreDownloadOutcome::NoReleasePublished);
    };

    if let Some(expected) = expected_version {
        let matches = normalize_tap_version(expected).is_some_and(|expected_norm| {
            expected_norm.eq_ignore_ascii_case(&target.latest_version)
        });
        if !matches {
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "Verge Tap release changed: expected {}, found {}. Check for updates again.",
                    expected.trim(),
                    target.latest_version
                ),
            ));
        }
    }

    if tap_version_is_up_to_date(current_version, &target.latest_version) {
        return Ok(TapCoreDownloadOutcome::AlreadyUpToDate {
            current_version: current_version.and_then(normalize_tap_version),
            latest_version: target.latest_version,
        });
    }

    let asset_bytes = transport.download_bytes(
        &target.asset.browser_download_url,
        TAP_RELEASE_MAX_ASSET_BYTES,
        &target.asset.name,
    )?;

    if let Some(checksum_asset) = &target.checksum_asset
        && checksum_asset
            .browser_download_url
            .starts_with(TAP_RELEASE_DOWNLOAD_PREFIX)
    {
        let checksum_bytes = transport.download_bytes(
            &checksum_asset.browser_download_url,
            TAP_RELEASE_MAX_METADATA_BYTES,
            &checksum_asset.name,
        )?;
        let checksum_text = String::from_utf8(checksum_bytes).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("checksum asset {} is not valid UTF-8", checksum_asset.name),
            )
        })?;
        let expected_sha256 = parse_checksum_for_asset(&checksum_text, &target.asset.name)?;
        let actual_sha256 = hex::encode(Sha256::digest(&asset_bytes));
        if actual_sha256 != expected_sha256 {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "SHA-256 verification failed for {}: expected {expected_sha256}, got {actual_sha256}",
                    target.asset.name
                ),
            ));
        }
    }

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let staging_dir = tap_updates_dir(data_dir).join(format!("tap-{}-{nonce}", std::process::id()));
    let staged_binary =
        match extract_tap_asset_to_staging(&target.asset.name, &asset_bytes, &staging_dir) {
            Ok(binary) => binary,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging_dir);
                return Err(error);
            }
        };

    Ok(TapCoreDownloadOutcome::Downloaded {
        latest_version: target.latest_version,
        staged_binary,
        staging_dir,
    })
}

/// Check GitHub Releases for `zzzgydi/verge-tap`, download + verify SHA-256 (when published),
/// and extract the new binary into a temporary staging directory.
pub fn prepare_tap_core_update(
    data_dir: &Path,
    current_version: Option<&str>,
    expected_version: Option<&str>,
) -> Result<TapCoreDownloadOutcome, AppError> {
    let mut transport = HttpTapReleaseTransport::default();
    prepare_tap_core_update_with(
        &mut transport,
        data_dir,
        current_version,
        expected_version,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
}

/// Atomically install a staged `verge-tapd` executable into `<data_dir>/runtime/bin/verge-tapd[.exe]`.
pub fn install_tap_core_binary(staged_binary: &Path, data_dir: &Path) -> Result<PathBuf, AppError> {
    let dest = managed_tapd_path(data_dir);
    let bin_dir = dest
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::StorageFailed, "invalid managed tapd path"))?;
    fs::create_dir_all(bin_dir).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to create {}: {error}", bin_dir.display()),
        )
    })?;

    let temp_path = bin_dir.join(format!(".{TAPD_BINARY_NAME}.tmp.{}", std::process::id()));
    let bytes = fs::read(staged_binary).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to read staged verge-tapd binary: {error}"),
        )
    })?;
    {
        let mut file = fs::File::create(&temp_path).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to create temp binary {}: {error}",
                    temp_path.display()
                ),
            )
        })?;
        file.write_all(&bytes).map_err(|error| {
            let _ = fs::remove_file(&temp_path);
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to write temp binary {}: {error}",
                    temp_path.display()
                ),
            )
        })?;
        let _ = file.sync_all();
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&temp_path);
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!("failed to chmod verge-tapd: {error}"),
            ));
        }
        if let Err(error) = fs::rename(&temp_path, &dest) {
            let _ = fs::remove_file(&temp_path);
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to install verge-tapd to {}: {error}",
                    dest.display()
                ),
            ));
        }
    }

    #[cfg(windows)]
    {
        let backup = bin_dir.join(format!(".{TAPD_BINARY_NAME}.bak.{}", std::process::id()));
        let had_existing = dest.is_file();
        if had_existing {
            let _ = fs::remove_file(&backup);
            fs::rename(&dest, &backup).map_err(|error| {
                let _ = fs::remove_file(&temp_path);
                AppError::new(
                    ErrorCode::StorageFailed,
                    format!("failed to back up existing verge-tapd: {error}"),
                )
            })?;
        }
        if let Err(error) = fs::rename(&temp_path, &dest) {
            let _ = fs::remove_file(&temp_path);
            if had_existing {
                let _ = fs::rename(&backup, &dest);
            }
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to install verge-tapd to {}: {error}",
                    dest.display()
                ),
            ));
        }
        if had_existing {
            let _ = fs::remove_file(&backup);
        }
    }

    invalidate_tap_binary_cache(&dest);
    Ok(dest)
}

pub fn resolve_tapd_binary(
    env_override: Option<PathBuf>,
    data_dir: &Path,
    bundled_resources: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = env_override
        && path.is_file()
    {
        return Some(path);
    }

    let managed = managed_tapd_path(data_dir);
    if managed.is_file() {
        return Some(managed);
    }

    if let Some(resources) = bundled_resources {
        for candidate in [
            resources.join("bin").join(TAPD_BINARY_NAME),
            resources.join("sidecar").join(TAPD_BINARY_NAME),
            resources.join(TAPD_BINARY_NAME),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(TAPD_BINARY_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if cfg!(debug_assertions) {
        let mut roots = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
        {
            roots.push(parent.to_path_buf());
        }
        if let Some(candidate) = resolve_dev_sibling_tapd(&roots) {
            return Some(candidate);
        }
    }

    None
}

pub(crate) fn resolve_dev_sibling_tapd(roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        for ancestor in root.ancestors().take(6) {
            let candidate = ancestor
                .join("verge-tap")
                .join("bin")
                .join(TAPD_BINARY_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn allocate_loopback_port() -> Result<u16, AppError> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to allocate loopback port: {error}"),
        )
    })?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("failed to read allocated loopback port: {error}"),
            )
        })
}

pub struct TapdProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    ready: TapReadyMessage,
    proxy_port: u16,
    return_port: u16,
    stderr_tail: Arc<Mutex<VecDeque<u8>>>,
    logs: Arc<Mutex<VecDeque<TapLogEntry>>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl TapdProcess {
    pub fn spawn(
        binary: &Path,
        data_dir: &Path,
        return_port: u16,
        config: &TapCaptureConfig,
    ) -> Result<Self, AppError> {
        Self::spawn_with_mode(binary, data_dir, return_port, config, false)
    }

    pub(crate) fn spawn_with_mode(
        binary: &Path,
        data_dir: &Path,
        return_port: u16,
        config: &TapCaptureConfig,
        temporary: bool,
    ) -> Result<Self, AppError> {
        config.validate()?;
        let normalized = config.normalized();

        if !binary.is_file() {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format!("verge-tapd binary not found at {}", binary.display()),
            ));
        }
        if return_port == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "tap return_port must be non-zero",
            ));
        }

        fs::create_dir_all(data_dir).map_err(|error| {
            AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "failed to create tap data dir {}: {error}",
                    data_dir.display()
                ),
            )
        })?;

        let mut command = Command::new(binary);
        command
            .arg("--data-dir")
            .arg(data_dir)
            .arg("--proxy-addr")
            .arg("127.0.0.1:0")
            .arg("--api-addr")
            .arg("127.0.0.1:0")
            .arg("--upstream")
            .arg(format!("http://127.0.0.1:{return_port}"))
            .arg("--ready-json")
            .arg("--exit-on-stdin-eof")
            .arg("--parent-pid")
            .arg(std::process::id().to_string())
            .arg("--no-runtime-file")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if temporary {
            command.arg("--temporary-capture");
        }
        if !normalized.bypass_hosts.is_empty() {
            command
                .arg("--bypass")
                .arg(normalized.bypass_hosts.join(","));
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = command.spawn().map_err(|error| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                format!("failed to spawn {}: {error}", binary.display()),
            )
        })?;

        let Some(stdin) = child.stdin.take() else {
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stdin pipe unavailable",
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            drop(stdin);
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stdout pipe unavailable",
            ));
        };
        let Some(stderr) = child.stderr.take() else {
            drop(stdin);
            kill_and_reap(&mut child);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "verge-tapd stderr pipe unavailable",
            ));
        };

        let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(1024)));
        let stderr_buffer = Arc::clone(&stderr_tail);
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(256)));
        let logs_buffer = Arc::clone(&logs);
        let stderr_thread = thread::spawn(move || {
            drain_stderr(stderr, stderr_buffer, logs_buffer);
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let outcome = reader.read_line(&mut line).map(|bytes| (bytes, line));
            let _ = ready_tx.send(outcome);
        });

        let ready_line = match ready_rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok((bytes, line))) if bytes > 0 => line,
            Ok(Ok(_)) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        "verge-tapd exited before emitting ready handshake",
                        &detail,
                    ),
                ));
            }
            Ok(Err(error)) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        &format!("failed reading verge-tapd ready handshake: {error}"),
                        &detail,
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::RequestTimeout,
                    format_startup_error(
                        "timed out waiting for verge-tapd ready handshake",
                        &detail,
                    ),
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        "verge-tapd ready handshake reader terminated unexpectedly",
                        &detail,
                    ),
                ));
            }
        };

        let ready: TapReadyMessage = match serde_json::from_str(ready_line.trim()) {
            Ok(parsed) => parsed,
            Err(error) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                let detail = read_stderr_tail(&stderr_tail);
                return Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format_startup_error(
                        &format!("invalid verge-tapd ready JSON: {error}"),
                        &detail,
                    ),
                ));
            }
        };

        if ready.r#type != "ready" {
            drop(stdin);
            kill_and_reap(&mut child);
            let _ = stderr_thread.join();
            let detail = read_stderr_tail(&stderr_tail);
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format_startup_error(
                    &format!("unexpected verge-tapd handshake type {:?}", ready.r#type),
                    &detail,
                ),
            ));
        }

        let proxy_port = match parse_addr_port(&ready.proxy_addr) {
            Ok(port) => port,
            Err(error) => {
                drop(stdin);
                kill_and_reap(&mut child);
                let _ = stderr_thread.join();
                return Err(error);
            }
        };

        Ok(Self {
            child,
            stdin: Some(stdin),
            ready,
            proxy_port,
            return_port,
            stderr_tail,
            logs,
            stderr_thread: Some(stderr_thread),
        })
    }

    pub fn ready(&self) -> &TapReadyMessage {
        &self.ready
    }

    pub fn proxy_port(&self) -> u16 {
        self.proxy_port
    }

    pub fn return_port(&self) -> u16 {
        self.return_port
    }

    pub fn stderr_tail(&self) -> String {
        read_stderr_tail(&self.stderr_tail)
    }

    pub fn logs(&self) -> Vec<TapLogEntry> {
        let Ok(guard) = self.logs.lock() else {
            return Vec::new();
        };
        let mut entries: Vec<_> = guard.iter().cloned().collect();
        drop(guard);
        // Also scrub snapshots retained after the process and its credentials are gone.
        if !self.ready.ui_token.is_empty() {
            for entry in &mut entries {
                if entry.payload.contains(&self.ready.ui_token) {
                    entry.payload = entry.payload.replace(&self.ready.ui_token, "[REDACTED]");
                }
            }
        }
        entries
    }

    pub fn clear_logs(&self) {
        if let Ok(mut guard) = self.logs.lock() {
            guard.clear();
        }
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        self.stdin.take();

        if matches!(self.child.try_wait(), Ok(Some(_))) {
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
            return;
        }

        #[cfg(unix)]
        {
            let pid = self.child.id();
            if let Ok(pid) = libc::pid_t::try_from(pid)
                && pid > 0
            {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGTERM);
                }
            }
        }

        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    if let Some(handle) = self.stderr_thread.take() {
                        let _ = handle.join();
                    }
                    return;
                }
                Ok(None) => thread::sleep(STOP_POLL_INTERVAL),
                Err(_) => break,
            }
        }

        kill_and_reap(&mut self.child);
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TapdProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn drain_stderr(
    mut reader: impl Read,
    buffer: Arc<Mutex<VecDeque<u8>>>,
    logs: Arc<Mutex<VecDeque<TapLogEntry>>>,
) {
    let mut chunk = [0u8; 1024];
    let mut pending_line = Vec::with_capacity(256);
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if let Ok(mut guard) = buffer.lock() {
                    let slice = if count >= MAX_STDERR_BYTES {
                        guard.clear();
                        &chunk[count - MAX_STDERR_BYTES..count]
                    } else {
                        let overflow = (guard.len() + count).saturating_sub(MAX_STDERR_BYTES);
                        for _ in 0..overflow {
                            guard.pop_front();
                        }
                        &chunk[..count]
                    };
                    guard.extend(slice.iter().copied());
                }
                for &byte in &chunk[..count] {
                    if byte == b'\n' {
                        flush_log_line(&mut pending_line, &logs);
                    } else {
                        pending_line.push(byte);
                        if pending_line.len() >= MAX_TAP_PENDING_LINE_BYTES {
                            flush_log_line(&mut pending_line, &logs);
                        }
                    }
                }
            }
        }
    }
    if !pending_line.is_empty() {
        flush_log_line(&mut pending_line, &logs);
    }
}

fn flush_log_line(pending_line: &mut Vec<u8>, logs: &Arc<Mutex<VecDeque<TapLogEntry>>>) {
    if pending_line.is_empty() {
        return;
    }
    let raw = String::from_utf8_lossy(pending_line);
    let trimmed = raw.trim_end_matches('\r').trim();
    if !trimmed.is_empty() {
        let entry = TapLogEntry {
            level: infer_tap_log_level(trimmed).to_owned(),
            payload: trimmed.to_owned(),
        };
        if let Ok(mut guard) = logs.lock() {
            while guard.len() >= MAX_TAP_LOG_LINES {
                guard.pop_front();
            }
            guard.push_back(entry);
        }
    }
    pending_line.clear();
}

pub(crate) fn infer_tap_log_level(line: &str) -> &'static str {
    let lower = line.to_ascii_lowercase();
    if lower.contains("level=error")
        || lower.contains("level=fatal")
        || lower.contains("\"level\":\"error\"")
        || lower.contains("\"level\":\"fatal\"")
        || lower.contains("[error]")
        || lower.contains("[err]")
        || lower.contains("[fatal]")
        || lower.starts_with("error:")
        || lower.starts_with("err:")
        || lower.starts_with("fatal:")
        || lower.starts_with("panic:")
        || lower.contains(" error ")
        || lower.contains(" fatal ")
        || lower.contains(" error: ")
    {
        "error"
    } else if lower.contains("level=warn")
        || lower.contains("\"level\":\"warn")
        || lower.contains("[warn]")
        || lower.contains("[warning]")
        || lower.starts_with("warn:")
        || lower.starts_with("warning:")
        || lower.contains(" warn ")
        || lower.contains(" warning ")
        || lower.contains(" warn: ")
        || lower.contains(" warning: ")
    {
        "warning"
    } else if lower.contains("level=debug")
        || lower.contains("level=trace")
        || lower.contains("\"level\":\"debug\"")
        || lower.contains("\"level\":\"trace\"")
        || lower.contains("[debug]")
        || lower.contains("[trace]")
        || lower.starts_with("debug:")
        || lower.contains(" debug ")
        || lower.contains(" debug: ")
    {
        "debug"
    } else {
        "info"
    }
}

fn read_stderr_tail(buffer: &Arc<Mutex<VecDeque<u8>>>) -> String {
    let Ok(guard) = buffer.lock() else {
        return String::new();
    };
    let bytes: Vec<u8> = guard.iter().copied().collect();
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

fn format_startup_error(summary: &str, stderr: &str) -> String {
    if stderr.is_empty() {
        summary.to_owned()
    } else {
        format!("{summary}: {stderr}")
    }
}

fn parse_addr_port(addr: &str) -> Result<u16, AppError> {
    let port = addr
        .parse::<SocketAddr>()
        .ok()
        .map(|socket| socket.port())
        .or_else(|| {
            addr.rsplit_once(':')
                .and_then(|(_, raw)| raw.parse::<u16>().ok())
        });
    match port {
        Some(port) if port != 0 => Ok(port),
        _ => Err(AppError::new(
            ErrorCode::CoreUnavailable,
            format!("invalid verge-tapd proxy_addr {addr:?}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn infer_tap_log_level_recognizes_common_formats_and_falls_back_to_info() {
        assert_eq!(
            infer_tap_log_level("time=2026-12-25 level=ERROR msg=\"dial failed\""),
            "error"
        );
        assert_eq!(
            infer_tap_log_level("2026/12/25 18:00:00 WARN upstream slow"),
            "warning"
        );
        assert_eq!(
            infer_tap_log_level("[DEBUG] tls handshake started"),
            "debug"
        );
        assert_eq!(
            infer_tap_log_level("2026/12/25 18:00:00 listening on 127.0.0.1:8888"),
            "info"
        );
        assert_eq!(
            infer_tap_log_level("GET https://example.com/debug?error=nil 200"),
            "info"
        );
    }

    #[test]
    fn drain_stderr_captures_bounded_log_ring_and_preserves_stderr_tail() {
        use std::fmt::Write as _;
        let mut input = String::new();
        for index in 0..(MAX_TAP_LOG_LINES + 25) {
            let level = match index % 4 {
                0 => "ERROR",
                1 => "WARN",
                2 => "DEBUG",
                _ => "INFO",
            };
            write!(input, "time=2026 level={level} msg=line-{index}\r\n").unwrap();
        }
        input.push_str("trailing partial line without newline");

        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        drain_stderr(
            Cursor::new(input.as_bytes()),
            Arc::clone(&tail),
            Arc::clone(&logs),
        );

        let entries: Vec<TapLogEntry> = logs.lock().unwrap().iter().cloned().collect();
        assert_eq!(entries.len(), MAX_TAP_LOG_LINES);
        assert_eq!(
            entries.first().unwrap().payload,
            "time=2026 level=DEBUG msg=line-26"
        );
        assert_eq!(entries.first().unwrap().level, "debug");
        assert_eq!(
            entries.last().unwrap().payload,
            "trailing partial line without newline"
        );
        assert_eq!(entries.last().unwrap().level, "info");
        assert!(read_stderr_tail(&tail).ends_with("trailing partial line without newline"));
    }

    #[test]
    fn parse_tap_version_output_handles_common_cli_formats() {
        assert_eq!(
            parse_tap_version_output("verge-tapd v0.2.1 (commit abcdef)\n").as_deref(),
            Some("0.2.1")
        );
        assert_eq!(
            parse_tap_version_output("verge-tapd 0.1.0\n").as_deref(),
            Some("0.1.0")
        );
        assert_eq!(parse_tap_version_output("v1.3.4").as_deref(), Some("1.3.4"));
        assert_eq!(
            parse_tap_version_output("verge-tapd dev").as_deref(),
            Some("dev")
        );
        assert_eq!(parse_tap_version_output("   \n  "), None);
    }

    #[test]
    fn tap_release_selects_windows_zip_over_darwin_tarball() {
        let assets = [
            "verge-tapd-0.1.0-darwin-amd64.tar.gz",
            "verge-tapd-0.1.0-darwin-arm64.tar.gz",
            "verge-tapd-0.1.0-windows-386.zip",
            "verge-tapd-0.1.0-windows-amd64.zip",
            "verge-tapd-0.1.0-windows-arm64.zip",
            "SHA256SUMS.txt",
        ]
        .map(|name| TapReleaseAssetJson {
            name: name.into(),
            browser_download_url: format!("{TAP_RELEASE_DOWNLOAD_PREFIX}v0.1.0/{name}"),
        });
        for (arch, expected) in [("x86_64", "amd64"), ("aarch64", "arm64")] {
            let asset = select_tap_release_asset(&assets, "windows", arch).unwrap();
            assert_eq!(
                asset.name,
                format!("verge-tapd-0.1.0-windows-{expected}.zip")
            );
            assert_eq!(find_checksum_asset(&assets, &asset.name), Some(&assets[5]));
            assert!(select_tap_release_asset(&assets[..2], "windows", arch).is_none());
        }
    }

    #[test]
    fn tap_release_asset_and_checksum_selection_match_host() {
        let assets = vec![
            TapReleaseAssetJson {
                name: "verge-tapd-darwin-arm64.tar.gz".into(),
                browser_download_url:
                    "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz"
                        .into(),
            },
            TapReleaseAssetJson {
                name: "verge-tapd-darwin-arm64.tar.gz.sha256".into(),
                browser_download_url:
                    "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz.sha256"
                        .into(),
            },
            TapReleaseAssetJson {
                name: "verge-tapd-linux-amd64.tar.gz".into(),
                browser_download_url:
                    "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-linux-amd64.tar.gz"
                        .into(),
            },
        ];
        let picked = select_tap_release_asset(&assets, "macos", "aarch64").unwrap();
        assert_eq!(picked.name, "verge-tapd-darwin-arm64.tar.gz");
        let sha = find_checksum_asset(&assets, &picked.name).unwrap();
        assert_eq!(sha.name, "verge-tapd-darwin-arm64.tar.gz.sha256");

        let digest = "a".repeat(64);
        let parsed = parse_checksum_for_asset(
            &format!("{digest}  verge-tapd-darwin-arm64.tar.gz\n"),
            "verge-tapd-darwin-arm64.tar.gz",
        )
        .unwrap();
        assert_eq!(parsed, digest);
        assert!(tap_version_is_up_to_date(Some("0.2.0"), "0.2.0"));
        assert!(tap_version_is_up_to_date(Some("v0.2.1"), "0.2.0"));
        assert!(!tap_version_is_up_to_date(Some("0.1.9"), "0.2.0"));
        assert!(!tap_version_is_up_to_date(None, "0.2.0"));
    }

    #[test]
    fn tap_diagnostics_capability_cache_tracks_binary_fingerprint_and_never_guesses_version() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "verge-tap-cap-cache-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let data_dir = root.join("data");
        let binary = managed_tapd_path(&data_dir);
        fs::create_dir_all(binary.parent().unwrap()).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&binary, "#!/bin/sh\necho 'verge-tapd 0.1.0'\n").unwrap();
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(not(unix))]
        {
            fs::write(&binary, b"legacy-0.1.0").unwrap();
        }

        #[cfg(unix)]
        assert_eq!(tap_version(&binary).as_deref(), Some("0.1.0"));
        // Even with version 0.1.0 probed, capability remains Unknown until /api/status is observed.
        assert_eq!(
            tap_diagnostics_capability(&binary),
            TapDiagnosticsCapability::Unknown
        );

        assert_eq!(
            record_tap_diagnostics_capability(&binary, false),
            TapDiagnosticsCapability::Legacy
        );
        assert_eq!(
            tap_diagnostics_capability(&binary),
            TapDiagnosticsCapability::Legacy
        );

        // Replacing the binary (e.g. a new 0.1.0 binary of different length) invalidates the cache.
        fs::write(
            &binary,
            "#!/bin/sh\n# upgraded 0.1.0\necho 'verge-tapd 0.1.0'\n",
        )
        .unwrap();
        assert_eq!(
            tap_diagnostics_capability(&binary),
            TapDiagnosticsCapability::Unknown
        );

        assert_eq!(
            record_tap_diagnostics_capability(&binary, true),
            TapDiagnosticsCapability::Supported
        );
        assert_eq!(
            tap_diagnostics_capability(&binary),
            TapDiagnosticsCapability::Supported
        );

        // Installing over the managed path via install_tap_core_binary clears cached capability
        // even when file length and coarse mtime match.
        let staged = root.join("staged-tapd");
        fs::write(
            &staged,
            "#!/bin/sh\n# replaced 0.1.0\necho 'verge-tapd 0.1.0'\n",
        )
        .unwrap();
        let installed = install_tap_core_binary(&staged, &data_dir).unwrap();
        assert_eq!(installed, binary);
        assert_eq!(
            tap_diagnostics_capability(&binary),
            TapDiagnosticsCapability::Unknown
        );

        let _ = fs::remove_dir_all(root);
    }

    struct FakeTapReleaseTransport {
        metadata: Result<Option<Vec<u8>>, AppError>,
        downloads: HashMap<String, Result<Vec<u8>, AppError>>,
        metadata_urls: Vec<String>,
        downloaded_urls: Vec<String>,
    }

    impl FakeTapReleaseTransport {
        fn with_metadata(metadata: Option<Vec<u8>>) -> Self {
            Self {
                metadata: Ok(metadata),
                downloads: HashMap::new(),
                metadata_urls: Vec::new(),
                downloaded_urls: Vec::new(),
            }
        }
    }

    impl TapReleaseTransport for FakeTapReleaseTransport {
        fn fetch_release_metadata(&mut self, url: &str) -> Result<Option<Vec<u8>>, AppError> {
            self.metadata_urls.push(url.to_owned());
            self.metadata.clone()
        }

        fn download_bytes(
            &mut self,
            url: &str,
            _max_bytes: u64,
            label: &str,
        ) -> Result<Vec<u8>, AppError> {
            self.downloaded_urls.push(url.to_owned());
            self.downloads.get(url).cloned().unwrap_or_else(|| {
                Err(AppError::new(
                    ErrorCode::NotFound,
                    format!("unexpected test download for {label}: {url}"),
                ))
            })
        }
    }

    fn make_release_json(
        tag_name: &str,
        body: Option<&str>,
        draft: bool,
        prerelease: bool,
        asset_url: &str,
        include_checksum: bool,
    ) -> Vec<u8> {
        let mut assets = vec![serde_json::json!({
            "name": "verge-tapd-darwin-arm64.tar.gz",
            "browser_download_url": asset_url,
        })];
        if include_checksum {
            assets.push(serde_json::json!({
                "name": "verge-tapd-darwin-arm64.tar.gz.sha256",
                "browser_download_url": format!("{asset_url}.sha256"),
            }));
        }
        let mut value = serde_json::json!({
            "tag_name": tag_name,
            "draft": draft,
            "prerelease": prerelease,
            "assets": assets,
        });
        if let Some(body) = body {
            value["body"] = serde_json::json!(body);
        }
        serde_json::to_vec(&value).unwrap()
    }

    fn build_test_tar_gz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
        let mut tar = Vec::new();
        let mut header = [0u8; 512];
        let name_bytes = entry_name.as_bytes();
        header[..name_bytes.len()].copy_from_slice(name_bytes);
        let size_octal = format!("{:011o}\0", payload.len());
        header[124..136].copy_from_slice(size_octal.as_bytes());
        header[156] = b'0';
        tar.extend_from_slice(&header);
        tar.extend_from_slice(payload);
        let remainder = payload.len() % 512;
        if remainder != 0 {
            tar.resize(tar.len() + (512 - remainder), 0);
        }
        tar.resize(tar.len() + 1024, 0);

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&tar).unwrap();
        encoder.finish().unwrap()
    }

    fn make_temp_test_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "verge-tap-update-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn check_tap_core_update_handles_unpublished_and_non_stable_releases() {
        let asset_url = "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz";

        let mut not_found = FakeTapReleaseTransport::with_metadata(None);
        assert_eq!(
            check_tap_core_update_with(&mut not_found, Some("0.1.0"), "macos", "aarch64").unwrap(),
            None
        );
        assert_eq!(not_found.metadata_urls, vec![TAP_RELEASE_API_URL]);
        assert!(not_found.downloaded_urls.is_empty());

        for (tag, draft, prerelease) in [
            ("v0.2.0", true, false),
            ("v0.2.0", false, true),
            ("   ", false, false),
            ("v", false, false),
        ] {
            let json = make_release_json(tag, Some("notes"), draft, prerelease, asset_url, false);
            let mut transport = FakeTapReleaseTransport::with_metadata(Some(json));
            assert_eq!(
                check_tap_core_update_with(&mut transport, None, "macos", "aarch64").unwrap(),
                None
            );
            assert!(transport.downloaded_urls.is_empty());
        }
    }

    #[test]
    fn check_tap_core_update_parses_release_notes_and_enforces_no_downgrade() {
        let asset_url = "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz";

        // Newer release with markdown notes.
        let json = make_release_json(
            "v0.2.0",
            Some("## Changes\n- Added diagnostics"),
            false,
            false,
            asset_url,
            true,
        );
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json));
        let status = check_tap_core_update_with(&mut transport, Some("0.1.9"), "macos", "aarch64")
            .unwrap()
            .unwrap();
        assert_eq!(
            status,
            AppUpdateStatus {
                current_version: Some("0.1.9".into()),
                latest_version: "0.2.0".into(),
                update_available: true,
                asset_url: asset_url.into(),
                release_notes: Some("## Changes\n- Added diagnostics".into()),
            }
        );
        assert!(transport.downloaded_urls.is_empty());

        // Not installed (`None`) counts as update_available; missing body becomes None.
        let json_missing_body = make_release_json("v0.2.0", None, false, false, asset_url, false);
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json_missing_body));
        let status = check_tap_core_update_with(&mut transport, None, "macos", "aarch64")
            .unwrap()
            .unwrap();
        assert_eq!(status.current_version, None);
        assert!(status.update_available);
        assert_eq!(status.release_notes, None);
        assert!(transport.downloaded_urls.is_empty());

        // Same version: not update_available; empty body becomes None.
        let json_empty_body = make_release_json("v0.2.0", Some(""), false, false, asset_url, false);
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json_empty_body));
        let status = check_tap_core_update_with(&mut transport, Some("0.2.0"), "macos", "aarch64")
            .unwrap()
            .unwrap();
        assert!(!status.update_available);
        assert_eq!(status.release_notes, None);
        assert!(transport.downloaded_urls.is_empty());

        // Installed version newer than latest: never downgrade; whitespace body becomes None.
        let json_blank_body =
            make_release_json("v0.2.0", Some("  \n\t "), false, false, asset_url, false);
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json_blank_body));
        let status = check_tap_core_update_with(&mut transport, Some("v0.2.1"), "macos", "aarch64")
            .unwrap()
            .unwrap();
        assert_eq!(status.current_version.as_deref(), Some("0.2.1"));
        assert!(!status.update_available);
        assert_eq!(status.release_notes, None);
        assert!(transport.downloaded_urls.is_empty());
    }

    #[test]
    fn check_tap_core_update_validates_platform_asset_and_official_host() {
        // Missing matching OS/arch asset.
        let macos_only = make_release_json(
            "v0.2.0",
            Some("notes"),
            false,
            false,
            "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz",
            false,
        );
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(macos_only));
        let error =
            check_tap_core_update_with(&mut transport, None, "linux", "x86_64").unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert!(transport.downloaded_urls.is_empty());

        // Untrusted download host.
        let foreign_host = make_release_json(
            "v0.2.0",
            Some("notes"),
            false,
            false,
            "https://evil.example.com/verge-tapd-darwin-arm64.tar.gz",
            false,
        );
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(foreign_host));
        let error =
            check_tap_core_update_with(&mut transport, None, "macos", "aarch64").unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(transport.downloaded_urls.is_empty());
    }

    #[test]
    fn prepare_tap_core_update_rejects_mismatched_expected_version_without_downloading() {
        let data_dir = make_temp_test_dir("expected-mismatch");
        let asset_url = "https://github.com/zzzgydi/verge-tap/releases/download/v0.3.0/verge-tapd-darwin-arm64.tar.gz";
        let json = make_release_json("v0.3.0", Some("release"), false, false, asset_url, true);

        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json.clone()));
        let error = prepare_tap_core_update_with(
            &mut transport,
            &data_dir,
            Some("0.1.9"),
            Some("0.2.0"),
            "macos",
            "aarch64",
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(transport.downloaded_urls.is_empty());
        assert!(!tap_updates_dir(&data_dir).exists());

        // Blank expected_version is also rejected before downloading.
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json));
        let error = prepare_tap_core_update_with(
            &mut transport,
            &data_dir,
            Some("0.1.9"),
            Some("   "),
            "macos",
            "aarch64",
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(transport.downloaded_urls.is_empty());
        assert!(!tap_updates_dir(&data_dir).exists());

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn prepare_tap_core_update_skips_download_for_up_to_date_downgrade_and_unpublished() {
        let data_dir = make_temp_test_dir("no-download");
        let asset_url = "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz";
        let json = make_release_json("v0.2.0", None, false, false, asset_url, false);

        // Installed version newer than latest: no downgrade and no download.
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json.clone()));
        let outcome = prepare_tap_core_update_with(
            &mut transport,
            &data_dir,
            Some("0.2.1"),
            Some("0.2.0"),
            "macos",
            "aarch64",
        )
        .unwrap();
        assert!(matches!(
            outcome,
            TapCoreDownloadOutcome::AlreadyUpToDate {
                current_version: Some(current),
                latest_version,
            } if current == "0.2.1" && latest_version == "0.2.0"
        ));
        assert!(transport.downloaded_urls.is_empty());
        assert!(!tap_updates_dir(&data_dir).exists());

        // Same version with expected_version = None.
        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json));
        let outcome = prepare_tap_core_update_with(
            &mut transport,
            &data_dir,
            Some("0.2.0"),
            None,
            "macos",
            "aarch64",
        )
        .unwrap();
        assert!(matches!(
            outcome,
            TapCoreDownloadOutcome::AlreadyUpToDate { .. }
        ));
        assert!(transport.downloaded_urls.is_empty());

        // 404 returns NoReleasePublished without downloading.
        let mut not_found = FakeTapReleaseTransport::with_metadata(None);
        let outcome = prepare_tap_core_update_with(
            &mut not_found,
            &data_dir,
            None,
            Some("0.2.0"),
            "macos",
            "aarch64",
        )
        .unwrap();
        assert!(matches!(
            outcome,
            TapCoreDownloadOutcome::NoReleasePublished
        ));
        assert!(not_found.downloaded_urls.is_empty());

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn prepare_tap_core_update_downloads_verifies_sha256_and_stages_when_expected_matches() {
        let data_dir = make_temp_test_dir("stage-ok");
        let asset_url = "https://github.com/zzzgydi/verge-tap/releases/download/v0.2.0/verge-tapd-darwin-arm64.tar.gz";
        let checksum_url = format!("{asset_url}.sha256");
        let json = make_release_json("v0.2.0", Some("notes"), false, false, asset_url, true);

        let binary_payload = b"#!/bin/sh\necho verge-tapd 0.2.0\n";
        let archive_bytes = build_test_tar_gz(TAPD_BINARY_NAME, binary_payload);
        let valid_sha = hex::encode(Sha256::digest(&archive_bytes));
        let checksum_body = format!("{valid_sha}  verge-tapd-darwin-arm64.tar.gz\n").into_bytes();

        let mut transport = FakeTapReleaseTransport::with_metadata(Some(json.clone()));
        transport
            .downloads
            .insert(asset_url.into(), Ok(archive_bytes.clone()));
        transport
            .downloads
            .insert(checksum_url.clone(), Ok(checksum_body));

        let outcome = prepare_tap_core_update_with(
            &mut transport,
            &data_dir,
            None,
            Some("v0.2.0"),
            "macos",
            "aarch64",
        )
        .unwrap();
        match outcome {
            TapCoreDownloadOutcome::Downloaded {
                latest_version,
                staged_binary,
                staging_dir,
            } => {
                assert_eq!(latest_version, "0.2.0");
                assert!(staging_dir.starts_with(tap_updates_dir(&data_dir)));
                assert_eq!(fs::read(&staged_binary).unwrap(), binary_payload);
            }
            other => panic!("expected Downloaded outcome, got {other:?}"),
        }
        assert_eq!(
            transport.downloaded_urls,
            vec![asset_url.to_owned(), checksum_url.clone()]
        );

        // Bad SHA-256 rejects before staging anything.
        let bad_data_dir = make_temp_test_dir("stage-bad-sha");
        let mut bad_transport = FakeTapReleaseTransport::with_metadata(Some(json));
        bad_transport
            .downloads
            .insert(asset_url.into(), Ok(archive_bytes));
        bad_transport.downloads.insert(
            checksum_url,
            Ok(format!("{}  verge-tapd-darwin-arm64.tar.gz\n", "0".repeat(64)).into_bytes()),
        );
        let error = prepare_tap_core_update_with(
            &mut bad_transport,
            &bad_data_dir,
            Some("0.1.9"),
            Some("0.2.0"),
            "macos",
            "aarch64",
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(!tap_updates_dir(&bad_data_dir).exists());

        let _ = fs::remove_dir_all(data_dir);
        let _ = fs::remove_dir_all(bad_data_dir);
    }
}
