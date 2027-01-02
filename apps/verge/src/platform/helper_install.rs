//! 特权 helper 的安装/修复/卸载。
//!
//! 约束：
//! - 提权只通过 `/usr/bin/osascript -e 'do shell script "..." with administrator privileges'`；
//! - 脚本由固定命令模板 + 校验过的绝对路径参数组成，不拼接任何用户输入；
//! - 安装前校验随包 helper 二进制的 SHA-256 与构建时记录值一致；
//! - 多步失败时回滚已完成步骤（等价于卸载），错误信息可读；
//! - 全部系统交互经 `CommandRunner` 注入，测试用 fake，不触达真实系统。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

use crate::domain::{AppError, ErrorCode};
use sha2::{Digest, Sha256};

use super::{CommandRunner, OSASCRIPT};

pub const HELPER_LABEL: &str = "com.zzzgydi.verge.helper";
pub const BUNDLED_HELPER_VERSION: &str = env!("VERGE_HELPER_VERSION");
#[cfg(unix)]
pub const HELPER_SOCKET_PATH: &str = "/var/run/verge-helper.sock";
#[cfg(windows)]
pub const HELPER_SOCKET_PATH: &str = verge_helper_protocol::WINDOWS_HELPER_PIPE_NAME;
#[cfg(not(windows))]
const HELPER_BINARY_NAME: &str = "verge-helper";
#[cfg(windows)]
const HELPER_BINARY_NAME: &str = "verge-helper.exe";
const HELPER_READY_TIMEOUT: Duration = Duration::from_secs(3);
const HELPER_READY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const HELPER_READY_PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// 安装落点布局。生产环境用 `system()`；测试注入临时目录。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperInstallLayout {
    /// /Library/PrivilegedHelperTools
    pub install_dir: PathBuf,
    /// /Library/LaunchDaemons
    pub daemons_dir: PathBuf,
}

impl HelperInstallLayout {
    pub fn system() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                install_dir: PathBuf::from("/Library/PrivilegedHelperTools"),
                daemons_dir: PathBuf::from("/Library/LaunchDaemons"),
            }
        }
        #[cfg(target_os = "linux")]
        {
            Self {
                install_dir: PathBuf::from("/usr/local/libexec"),
                daemons_dir: PathBuf::from("/etc/systemd/system"),
            }
        }
        #[cfg(windows)]
        {
            let base = std::env::var_os("ProgramData")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
            let dir = base.join("Verge").join("helper");
            Self {
                install_dir: dir.clone(),
                daemons_dir: dir,
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            Self {
                install_dir: PathBuf::from("/usr/local/libexec"),
                daemons_dir: PathBuf::from("/etc/systemd/system"),
            }
        }
    }

    pub fn helper_binary(&self) -> PathBuf {
        self.install_dir.join(HELPER_BINARY_NAME)
    }

    pub fn daemon_plist(&self) -> PathBuf {
        self.daemons_dir.join(format!("{HELPER_LABEL}.plist"))
    }
}

/// NixOS generates `/etc/systemd/system` from its configuration, so the app
/// cannot install or remove a unit there.
pub fn helper_managed_by_nixos() -> bool {
    // Interface tests must read the same on a NixOS development machine.
    static NIXOS: LazyLock<bool> = LazyLock::new(|| {
        cfg!(target_os = "linux") && !cfg!(test) && Path::new("/etc/NIXOS").exists()
    });
    *NIXOS
}

/// 随包 helper 二进制 + 构建时记录的预期 SHA-256。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperBundle {
    pub binary: PathBuf,
    pub expected_sha256: String,
}

/// 当前进程若位于 `.app` 内，返回其 Resources 目录；否则 None。
pub fn bundled_resources_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let parent = executable.parent()?;
    #[cfg(target_os = "macos")]
    {
        let contents = parent.parent()?;
        (parent.file_name()? == "MacOS" && contents.file_name()? == "Contents")
            .then(|| contents.join("Resources"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        parent
            .join("helper")
            .join(HELPER_BINARY_NAME)
            .is_file()
            .then(|| parent.to_path_buf())
    }
}

/// 在 `.app` Resources 下定位 helper 二进制与构建期摘要文件
/// （布局见 apps/verge/scripts/build-macos-app.sh）。
pub fn discover_bundled_helper(resources: &Path) -> Result<HelperBundle, AppError> {
    let binary = resources.join("helper").join(HELPER_BINARY_NAME);
    if !binary.is_file() {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            format!(
                "bundled helper not found at {}; package the app with apps/verge/scripts/build-macos-app.sh first",
                binary.display()
            ),
        ));
    }
    let digest_path = resources.join("helper").join("verge-helper.sha256");
    let expected = fs::read_to_string(&digest_path)
        .map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "bundled helper digest missing at {}: {error}",
                    digest_path.display()
                ),
            )
        })?
        .trim()
        .to_owned();
    Ok(HelperBundle {
        binary,
        expected_sha256: expected,
    })
}

/// 允许连接 helper 的 UID 取当前真实用户。
pub fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// 安装器：全部特权动作经注入的 runner 执行（macOS osascript / Linux pkexec / Windows UAC）。
pub struct MacHelperInstaller<R> {
    #[cfg_attr(windows, allow(dead_code))]
    runner: R,
    layout: HelperInstallLayout,
    #[cfg_attr(windows, allow(dead_code))]
    uid: u32,
    socket_path: Option<PathBuf>,
    ready_timeout: Duration,
    poll_interval: Duration,
    expected_helper_version: Option<String>,
    #[cfg(windows)]
    windows_core: Option<(PathBuf, String, PathBuf)>,
}

impl<R: CommandRunner> MacHelperInstaller<R> {
    pub fn new(runner: R, layout: HelperInstallLayout, uid: u32) -> Result<Self, AppError> {
        for (name, path) in [
            ("install dir", &layout.install_dir),
            ("launch daemons dir", &layout.daemons_dir),
        ] {
            if !path.is_absolute() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    format!("helper {name} must be an absolute path"),
                ));
            }
        }
        let socket_path =
            (layout == HelperInstallLayout::system()).then(|| PathBuf::from(HELPER_SOCKET_PATH));
        Ok(Self {
            runner,
            layout,
            uid,
            socket_path,
            ready_timeout: HELPER_READY_TIMEOUT,
            poll_interval: HELPER_READY_POLL_INTERVAL,
            expected_helper_version: Some(BUNDLED_HELPER_VERSION.to_owned()),
            #[cfg(windows)]
            windows_core: None,
        })
    }

    #[cfg(windows)]
    pub fn set_windows_core_target(
        &mut self,
        core_source: PathBuf,
        core_sha256: String,
        data_dir: PathBuf,
    ) {
        self.windows_core = Some((core_source, core_sha256, data_dir));
    }

    /// 安装/修复：校验来源摘要 → 单次提权原子脚本（清残留 + 拷二进制与 plist +
    /// 落盘后 root SHA-256 复核 + 内联写 plist + bootstrap + kickstart，
    /// 失败时在同一特权会话内回滚）→ 有界轮询等待 socket 就绪。
    pub fn install(&mut self, bundle: &HelperBundle) -> Result<(), AppError> {
        let expected_sha256 = verify_bundle_source(bundle)?;
        #[cfg(windows)]
        {
            let (core_source, core_sha256, data_dir) =
                self.windows_core.as_ref().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::PlatformFailed,
                        "Windows helper installation requires a verified Mihomo core binary and data directory",
                    )
                })?;
            install_windows_helper(
                &bundle.binary,
                &expected_sha256,
                core_source,
                core_sha256,
                data_dir,
            )?;
            if let Some(socket) = &self.socket_path {
                let timeout = self.ready_timeout.max(Duration::from_secs(10));
                wait_for_helper_ready_with_expected(
                    socket,
                    timeout,
                    self.poll_interval,
                    Some((core_sha256.as_str(), data_dir.as_path())),
                    self.expected_helper_version.as_deref(),
                )?;
            }
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            let script =
                linux_install_script(&self.layout, &bundle.binary, &expected_sha256, self.uid)?;
            run_pkexec_script(&mut self.runner, "install", &script)?;
            if let Some(socket) = &self.socket_path {
                wait_for_helper_ready_with_expected(
                    socket,
                    self.ready_timeout,
                    self.poll_interval,
                    None,
                    self.expected_helper_version.as_deref(),
                )?;
            }
            Ok(())
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let install = install_script(&self.layout, &bundle.binary, &expected_sha256, self.uid)?;
            if let Err(cause) = self.run_privileged(&install) {
                if is_user_canceled(&cause) {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        format!("helper install canceled by user: {cause}"),
                    ));
                }
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("helper install failed: {cause}"),
                ));
            }
            if let Some(socket) = &self.socket_path {
                wait_for_helper_ready_with_expected(
                    socket,
                    self.ready_timeout,
                    self.poll_interval,
                    None,
                    self.expected_helper_version.as_deref(),
                )?;
            }
            Ok(())
        }
    }

    /// 卸载：停止并移除系统服务、配置、二进制与通信端点（同一条提权路径）。
    pub fn uninstall(&mut self) -> Result<(), AppError> {
        #[cfg(windows)]
        {
            uninstall_windows_helper(&self.layout)
        }
        #[cfg(target_os = "linux")]
        {
            let script = linux_uninstall_script(&self.layout)?;
            run_pkexec_script(&mut self.runner, "uninstall", &script)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let script = uninstall_script(&self.layout)?;
            if let Err(cause) = self.run_privileged(&script) {
                if is_user_canceled(&cause) {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        format!("helper uninstall canceled by user: {cause}"),
                    ));
                }
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("helper uninstall failed: {cause}"),
                ));
            }
            Ok(())
        }
    }

    /// 单条提权执行：委托给自由函数，保持与 helper 安装同一条提权路径。
    #[cfg(not(any(windows, target_os = "linux")))]
    fn run_privileged(&mut self, script: &str) -> Result<(), AppError> {
        run_privileged_script(&mut self.runner, script)
    }
}

/// 单条提权执行（osascript 管理员授权）：脚本必须单行，经 AppleScript 字符串
/// 转义后交给 osascript。供 helper 安装与应用自身更新等场景复用同一条路径。
pub fn run_privileged_script<R: CommandRunner>(
    runner: &mut R,
    script: &str,
) -> Result<(), AppError> {
    if script.contains('\n') || script.contains('\r') {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "privileged helper script must be a single line",
        ));
    }
    let escaped = script.replace('\\', "\\\\").replace('"', "\\\"");
    runner
        .run(
            OSASCRIPT,
            &[
                "-e".into(),
                format!("do shell script \"{escaped}\" with administrator privileges"),
            ],
        )
        .map(|_| ())
}

/// 校验来源二进制 SHA-256 与构建时记录值一致；不一致直接拒绝。
fn normalize_sha256_hex(raw: &str) -> Result<String, AppError> {
    let expected = raw.trim().to_ascii_lowercase();
    if expected.len() != 64
        || !expected
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "bundled helper digest is malformed (expected 64 hex characters)",
        ));
    }
    Ok(expected)
}

fn is_symlink_or_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn verify_bundle_source(bundle: &HelperBundle) -> Result<String, AppError> {
    let expected = normalize_sha256_hex(&bundle.expected_sha256)?;
    let metadata = fs::symlink_metadata(&bundle.binary).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!(
                "cannot inspect bundled helper {}: {error}",
                bundle.binary.display()
            ),
        )
    })?;
    if is_symlink_or_reparse(&metadata) || !metadata.file_type().is_file() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "bundled helper {} must be a regular file, not a symlink",
                bundle.binary.display()
            ),
        ));
    }
    let bytes = fs::read(&bundle.binary).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!(
                "cannot read bundled helper {}: {error}",
                bundle.binary.display()
            ),
        )
    })?;
    let actual = hex::encode(Sha256::digest(bytes));
    if actual != expected {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("bundled helper SHA-256 mismatch: expected {expected}, got {actual}"),
        ));
    }
    Ok(expected)
}

/// 在单条提权脚本内用安全单引号字面量直接写出 LaunchDaemon plist，不经过用户可写暂存目录。
#[cfg(target_os = "macos")]
fn plist_write_command(
    helper: &Path,
    target_shell_expr: &str,
    uid: u32,
) -> Result<String, AppError> {
    let uid_text = uid.to_string();
    if uid_text.is_empty() || !uid_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "helper uid must contain ASCII digits only",
        ));
    }
    let content = daemon_plist(helper, Path::new(HELPER_SOCKET_PATH), uid)?;
    let mut quoted_lines = Vec::new();
    for line in content.lines() {
        if line
            .chars()
            .any(|character| character.is_control() || character == '\'')
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "generated LaunchDaemon plist contains unsafe characters",
            ));
        }
        quoted_lines.push(format!("'{line}'"));
    }
    Ok(format!(
        "/usr/bin/printf '%s\\n' {} > {target_shell_expr}",
        quoted_lines.join(" ")
    ))
}

#[cfg(target_os = "macos")]
fn validate_directory_command(quoted_dir: &str, check_root_owner: bool) -> String {
    let mut checks = vec![
        format!("[ ! -L {quoted_dir} ]"),
        format!("( [ -d {quoted_dir} ] || /bin/mkdir -p -m 755 {quoted_dir} )"),
        format!("[ -d {quoted_dir} ]"),
        format!("[ ! -L {quoted_dir} ]"),
    ];
    if check_root_owner {
        checks.push(format!(
            "[ \"$(/usr/bin/stat -f '%u' {quoted_dir})\" -eq 0 ]"
        ));
    }
    checks.push(format!(
        "[ \"$((0$(/usr/bin/stat -f '%Lp' {quoted_dir}) & 022))\" -eq 0 ]"
    ));
    checks.join(" && ")
}

/// 原子安装脚本：固定命令模板，路径参数经 `shell_quote` 校验后单引号包裹。
/// 在单次管理员授权内依次校验目标目录、在同卷 root 独占 0700 暂存目录以纯字节流写入
/// 新建普通文件（拒绝 symlink、不继承源 ACL/xattr）、设置 root:wheel 0755 并清除 ACL/xattr、
/// 先在暂存目录内执行 `/usr/bin/shasum -a 256` 复核摘要（不通过立即退出，不破坏已有生产文件）、
/// 在暂存目录内联写出 0644 plist，最后通过原子 `mv -f` 发布并执行 launchctl 重载。
#[cfg(target_os = "macos")]
fn install_script(
    layout: &HelperInstallLayout,
    source: &Path,
    expected_sha256: &str,
    uid: u32,
) -> Result<String, AppError> {
    build_install_script(layout, source, expected_sha256, uid, true)
}

#[cfg(target_os = "macos")]
fn build_install_script(
    layout: &HelperInstallLayout,
    source: &Path,
    expected_sha256: &str,
    uid: u32,
    privileged: bool,
) -> Result<String, AppError> {
    let expected = normalize_sha256_hex(expected_sha256)?;
    let helper = layout.helper_binary();
    let plist = layout.daemon_plist();
    let staging_template = layout.install_dir.join(".verge-install.XXXXXX");
    let quoted_install_dir = shell_quote(&layout.install_dir)?;
    let quoted_daemons_dir = shell_quote(&layout.daemons_dir)?;
    let quoted_staging_template = shell_quote(&staging_template)?;
    let quoted_source = shell_quote(source)?;
    let quoted_helper = shell_quote(&helper)?;
    let quoted_plist = shell_quote(&plist)?;
    let write_staged_plist = plist_write_command(&helper, "\"$STAGING/verge-helper.plist\"", uid)?;
    let mut steps = vec![
        validate_directory_command(&quoted_install_dir, privileged),
        validate_directory_command(&quoted_daemons_dir, privileged),
        format!("[ -f {quoted_source} ]"),
        format!("[ ! -L {quoted_source} ]"),
        "umask 077".to_owned(),
        format!("STAGING=\"$(/usr/bin/mktemp -d {quoted_staging_template})\""),
        "/bin/chmod 0700 \"$STAGING\"".to_owned(),
        "/bin/chmod -N \"$STAGING\"".to_owned(),
    ];
    if privileged {
        steps.push("/usr/sbin/chown root:wheel \"$STAGING\"".to_owned());
    }
    steps.push(format!(
        "/bin/cat < {quoted_source} > \"$STAGING/verge-helper\""
    ));
    if privileged {
        steps.push("/usr/sbin/chown root:wheel \"$STAGING/verge-helper\"".to_owned());
    }
    steps.extend([
        "/bin/chmod 0755 \"$STAGING/verge-helper\"".to_owned(),
        "/bin/chmod -N \"$STAGING/verge-helper\"".to_owned(),
        "[ -z \"$(/bin/ls -led \"$STAGING/verge-helper\" | /usr/bin/sed '1d')\" ]".to_owned(),
        "/usr/bin/xattr -c \"$STAGING/verge-helper\"".to_owned(),
        format!(
            "[ \"$(/usr/bin/shasum -a 256 \"$STAGING/verge-helper\" | /usr/bin/cut -d ' ' -f 1)\" = '{expected}' ]"
        ),
        write_staged_plist,
    ]);
    if privileged {
        steps.push("/usr/sbin/chown root:wheel \"$STAGING/verge-helper.plist\"".to_owned());
    }
    steps.extend([
        "/bin/chmod 0644 \"$STAGING/verge-helper.plist\"".to_owned(),
        "/bin/chmod -N \"$STAGING/verge-helper.plist\"".to_owned(),
        "[ -z \"$(/bin/ls -led \"$STAGING/verge-helper.plist\" | /usr/bin/sed '1d')\" ]".to_owned(),
        "/usr/bin/xattr -c \"$STAGING/verge-helper.plist\"".to_owned(),
        format!("[ ! -d {quoted_helper} ]"),
        format!("[ ! -d {quoted_plist} ]"),
        format!("/bin/mv -f \"$STAGING/verge-helper\" {quoted_helper}"),
        format!("/bin/mv -f \"$STAGING/verge-helper.plist\" {quoted_plist}"),
    ]);
    if privileged {
        steps.extend([
            format!("(/bin/launchctl bootout system/{HELPER_LABEL} || true)"),
            format!("/bin/launchctl bootstrap system {quoted_plist}"),
            format!("/bin/launchctl kickstart -k system/{HELPER_LABEL}"),
        ]);
    }
    Ok(format!(
        "STAGING=\"\"; trap 'rc=$?; [ -n \"$STAGING\" ] && /bin/rm -rf \"$STAGING\"; exit $rc' EXIT; {}",
        steps.join(" && ")
    ))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn is_user_canceled(error: &AppError) -> bool {
    let lower = error.message.to_ascii_lowercase();
    lower.contains("user canceled") || lower.contains("user cancelled") || lower.contains("-128")
}

enum ProbeOutcome {
    Ready,
    Pending(String),
    DeadlineExceeded,
}

fn probe_helper_ready(
    socket: &Path,
    deadline: Instant,
    windows_expected: Option<(&str, &Path)>,
    expected_helper_version: Option<&str>,
) -> ProbeOutcome {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return ProbeOutcome::DeadlineExceeded;
    }
    let client =
        super::MacHelperClient::new(socket).with_timeout(HELPER_READY_PROBE_TIMEOUT.min(remaining));
    match client.capabilities() {
        Ok(caps) => {
            if caps.protocol_version != verge_helper_protocol::PROTOCOL_VERSION
                || !caps.supports_platform_tun()
            {
                return ProbeOutcome::Pending("helper reported incompatible capabilities".into());
            }
            if let Some((expected_sha, expected_dir)) = windows_expected {
                let sha_ok = caps
                    .managed_core_sha256
                    .as_deref()
                    .is_some_and(|sha| sha.eq_ignore_ascii_case(expected_sha));
                if !sha_ok {
                    return ProbeOutcome::Pending(
                        "helper managed core SHA-256 does not match installed core".into(),
                    );
                }
                if !super::windows_data_dirs_match(expected_dir, caps.managed_data_dir.as_deref()) {
                    return ProbeOutcome::Pending(
                        "helper authorized data directory does not match active directory".into(),
                    );
                }
            }
            if let Some(expected_version) = expected_helper_version
                && verge_helper_protocol::helper_version_is_older(
                    caps.helper_version.as_deref(),
                    expected_version,
                )
            {
                return ProbeOutcome::Pending(format!(
                    "helper version {} is older than expected {expected_version}",
                    caps.helper_version.as_deref().unwrap_or("unknown")
                ));
            }
        }
        // A last, time-limited read should not mask the last valid capability response.
        Err(_) if Instant::now() >= deadline => return ProbeOutcome::DeadlineExceeded,
        Err(_) => {
            return ProbeOutcome::Pending(format!(
                "helper socket {} not ready yet",
                socket.display()
            ));
        }
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return ProbeOutcome::DeadlineExceeded;
    }
    let client =
        super::MacHelperClient::new(socket).with_timeout(HELPER_READY_PROBE_TIMEOUT.min(remaining));
    match client.status() {
        crate::domain::HelperStatus::Ready { .. } => ProbeOutcome::Ready,
        crate::domain::HelperStatus::NotInstalled => {
            ProbeOutcome::Pending(format!("helper socket {} not installed", socket.display()))
        }
        crate::domain::HelperStatus::Incompatible { message, .. } => {
            ProbeOutcome::Pending(format!("helper incompatible: {message}"))
        }
    }
}

fn wait_for_helper_ready_with_expected(
    socket: &Path,
    timeout: Duration,
    poll_interval: Duration,
    windows_expected: Option<(&str, &Path)>,
    expected_helper_version: Option<&str>,
) -> Result<(), AppError> {
    let deadline = Instant::now() + timeout;
    let mut last_reason = format!("helper socket {} did not become ready", socket.display());
    loop {
        match probe_helper_ready(socket, deadline, windows_expected, expected_helper_version) {
            ProbeOutcome::Ready => return Ok(()),
            ProbeOutcome::Pending(reason) => last_reason = reason,
            ProbeOutcome::DeadlineExceeded => {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!(
                        "helper did not become ready within {}ms: {last_reason}",
                        timeout.as_millis()
                    ),
                ));
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "helper did not become ready within {}ms: {last_reason}",
                    timeout.as_millis()
                ),
            ));
        }
        std::thread::sleep(poll_interval.min(remaining));
    }
}

/// 卸载/清理脚本：bootout 容忍“未加载”，文件删除幂等。
#[cfg(target_os = "macos")]
fn uninstall_script(layout: &HelperInstallLayout) -> Result<String, AppError> {
    Ok(format!(
        "/bin/launchctl bootout system/{HELPER_LABEL} || true; /bin/rm -f {} && /bin/rm -f {} && /bin/rm -f {}",
        shell_quote(&layout.daemon_plist())?,
        shell_quote(&layout.helper_binary())?,
        shell_quote(Path::new(HELPER_SOCKET_PATH))?,
    ))
}

/// LaunchDaemon plist：固定模板；label/socket/二进制路径来自常量与已校验路径，
/// UID 为数值，均不接受用户输入。
#[cfg(target_os = "macos")]
fn daemon_plist(helper: &Path, socket: &Path, uid: u32) -> Result<String, AppError> {
    if socket != Path::new(HELPER_SOCKET_PATH) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("helper socket must be fixed trusted path {HELPER_SOCKET_PATH}"),
        ));
    }
    let helper = plist_value(helper)?;
    let socket = plist_value(socket)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{HELPER_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{helper}</string>
        <string>--socket</string>
        <string>{socket}</string>
        <string>--uid</string>
        <string>{uid}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/var/log/verge-helper.log</string>
    <key>StandardErrorPath</key>
    <string>/var/log/verge-helper.log</string>
</dict>
</plist>
"#
    ))
}

/// plist 字符串值的防御性校验（路径不含 XML 特殊字符与控制字符）。
#[cfg(target_os = "macos")]
fn plist_value(path: &Path) -> Result<String, AppError> {
    let value = path
        .to_str()
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "helper path is not valid UTF-8"))?;
    if value
        .chars()
        .any(|character| character.is_control() || matches!(character, '<' | '>' | '&'))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("helper path '{value}' is not safe for the LaunchDaemon plist"),
        ));
    }
    Ok(value.to_owned())
}

/// shell 参数校验 + 单引号包裹：绝对路径、无控制字符、无单引号（有则拒绝而非转义）。
/// 提权脚本的所有路径参数必须经过它（应用更新替换脚本同用）。
pub fn shell_quote(path: &Path) -> Result<String, AppError> {
    let value = path
        .to_str()
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "helper path is not valid UTF-8"))?;
    if !path.is_absolute()
        || value
            .chars()
            .any(|character| character.is_control() || matches!(character, '\'' | '\\'))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("helper path '{value}' is not safe for the privileged script"),
        ));
    }
    Ok(format!("'{value}'"))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
const LINUX_SYSTEMD_UNIT_NAME: &str = "verge-helper.service";

#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux_systemd_unit(helper: &Path, socket: &Path, uid: u32) -> Result<String, AppError> {
    if socket != Path::new("/var/run/verge-helper.sock") {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "helper socket must be fixed trusted path /var/run/verge-helper.sock",
        ));
    }
    let helper_str = helper
        .to_str()
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "helper path is not valid UTF-8"))?;
    if !helper.is_absolute()
        || helper_str
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\' | '\n' | '\r'))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("helper path '{helper_str}' is not safe for systemd unit"),
        ));
    }
    Ok(format!(
        "[Unit]\n\
         Description=Verge Privileged Helper\n\
         After=network.target\n\n\
         [Service]\n\
         Type=simple\n\
         ExecStart={helper_str} --socket /var/run/verge-helper.sock --uid {uid}\n\
         Restart=on-failure\n\
         RestartSec=2\n\n\
         [Install]\n\
         WantedBy=multi-user.target\n"
    ))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux_install_script(
    layout: &HelperInstallLayout,
    source: &Path,
    expected_sha256: &str,
    uid: u32,
) -> Result<String, AppError> {
    let expected = normalize_sha256_hex(expected_sha256)?;
    let target_bin = layout.helper_binary();
    let unit_path = layout.daemons_dir.join(LINUX_SYSTEMD_UNIT_NAME);
    let unit_body = linux_systemd_unit(&target_bin, Path::new("/var/run/verge-helper.sock"), uid)?;
    let escaped_unit = unit_body.replace('\n', "\\n");
    let src_q = shell_quote(source)?;
    let dst_dir_q = shell_quote(&layout.install_dir)?;
    let daemons_dir_q = shell_quote(&layout.daemons_dir)?;
    let dst_bin_q = shell_quote(&target_bin)?;
    let unit_q = shell_quote(&unit_path)?;
    // Stage & verify SHA-256 in a root-only 0700 directory BEFORE touching any
    // running service or existing binary; back up prior files and restore on failure.
    Ok(format!(
        "umask 077 && \
         [ -f {src_q} ] && [ ! -L {src_q} ] && \
         mkdir -p {dst_dir_q} {daemons_dir_q} && \
         [ ! -L {dst_dir_q} ] && [ ! -L {daemons_dir_q} ] && \
         STAGE=$(mktemp -d {dst_dir_q}/.verge-helper-stage.XXXXXX) && \
         trap 'rm -rf \"$STAGE\"' EXIT && \
         install -o 0 -g 0 -m 755 {src_q} \"$STAGE/verge-helper\" && \
         printf '%s  %s\\n' '{expected}' \"$STAGE/verge-helper\" | sha256sum -c - >/dev/null && \
         printf '{escaped_unit}' > \"$STAGE/unit\" && chmod 644 \"$STAGE/unit\" && \
         if [ -f {dst_bin_q} ]; then cp -p {dst_bin_q} \"$STAGE/prev-bin\"; fi && \
         if [ -f {unit_q} ]; then cp -p {unit_q} \"$STAGE/prev-unit\"; fi && \
         if ! ( \
           systemctl stop {LINUX_SYSTEMD_UNIT_NAME} >/dev/null 2>&1 || true; \
           rm -f /var/run/verge-helper.sock && \
           mv -f \"$STAGE/verge-helper\" {dst_bin_q} && \
           mv -f \"$STAGE/unit\" {unit_q} && \
           systemctl daemon-reload && \
           systemctl enable --now {LINUX_SYSTEMD_UNIT_NAME} && \
           ( i=0; while [ $i -lt 50 ]; do if systemctl is-active --quiet {LINUX_SYSTEMD_UNIT_NAME} && [ -S /var/run/verge-helper.sock ]; then exit 0; fi; sleep 0.1; i=$((i+1)); done; exit 1 ) \
         ); then \
           if [ -f \"$STAGE/prev-bin\" ]; then mv -f \"$STAGE/prev-bin\" {dst_bin_q}; else rm -f {dst_bin_q}; fi; \
           if [ -f \"$STAGE/prev-unit\" ]; then mv -f \"$STAGE/prev-unit\" {unit_q}; systemctl daemon-reload >/dev/null 2>&1 || true; systemctl restart {LINUX_SYSTEMD_UNIT_NAME} >/dev/null 2>&1 || true; else systemctl disable --now {LINUX_SYSTEMD_UNIT_NAME} >/dev/null 2>&1 || true; rm -f {unit_q} /var/run/verge-helper.sock; systemctl daemon-reload >/dev/null 2>&1 || true; fi; \
           exit 1; \
         fi"
    ))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux_uninstall_script(layout: &HelperInstallLayout) -> Result<String, AppError> {
    let target_bin = layout.helper_binary();
    let unit_path = layout.daemons_dir.join(LINUX_SYSTEMD_UNIT_NAME);
    Ok(format!(
        "( ! systemctl is-active --quiet {LINUX_SYSTEMD_UNIT_NAME} && ! systemctl is-enabled --quiet {LINUX_SYSTEMD_UNIT_NAME} || systemctl disable --now {LINUX_SYSTEMD_UNIT_NAME} ) && \
         rm -f {} {} /var/run/verge-helper.sock && \
         systemctl daemon-reload",
        shell_quote(&unit_path)?,
        shell_quote(&target_bin)?,
    ))
}

#[cfg(any(target_os = "linux", all(test, unix)))]
const PKEXEC_CANCELED_EXIT_CODE: i32 = 126;

#[cfg(any(target_os = "linux", all(test, unix)))]
fn is_pkexec_cancel_text(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("request dismissed")
        || lower.contains("user canceled")
        || lower.contains("user cancelled")
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn run_pkexec_script<R: CommandRunner>(
    runner: &mut R,
    action: &str,
    script: &str,
) -> Result<(), AppError> {
    if script.contains('\n') || script.contains('\r') {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "privileged helper script must be a single line",
        ));
    }
    let output = runner
        .run_status(
            "pkexec",
            &["/bin/sh".into(), "-c".into(), script.to_owned()],
        )
        .map_err(|cause| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("helper {action} failed to invoke pkexec: {}", cause.message),
            )
        })?;
    if output.exit_code == Some(0) {
        return Ok(());
    }
    let stderr = output.stderr.trim();
    let stdout = output.stdout.trim();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if output.exit_code == Some(PKEXEC_CANCELED_EXIT_CODE)
        || (output.exit_code.is_none() && is_pkexec_cancel_text(detail))
    {
        let suffix = if detail.is_empty() {
            format!("pkexec exited with code {PKEXEC_CANCELED_EXIT_CODE}")
        } else {
            format!("pkexec exited with code {PKEXEC_CANCELED_EXIT_CODE}: {detail}")
        };
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!("helper {action} canceled by user: {suffix}"),
        ));
    }
    let reason = match (output.exit_code, detail.is_empty()) {
        (Some(code), false) => format!("pkexec exited with code {code}: {detail}"),
        (Some(code), true) => format!("pkexec exited with code {code}"),
        (None, false) => detail.to_owned(),
        (None, true) => "pkexec terminated unexpectedly".to_owned(),
    };
    Err(AppError::new(
        ErrorCode::PlatformFailed,
        format!("helper {action} failed: {reason}"),
    ))
}

#[cfg(windows)]
fn current_windows_user_sid() -> Result<String, AppError> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) == 0 {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "OpenProcessToken failed: {}",
                    std::io::Error::last_os_error()
                ),
            ));
        }
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &raw mut needed);
        if needed == 0 {
            CloseHandle(token);
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                "failed to query token user size",
            ));
        }
        let mut buffer = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "GetTokenInformation failed: {}",
                    std::io::Error::last_os_error()
                ),
            ));
        }
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut sid_ptr: windows_sys::core::PWSTR = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &raw mut sid_ptr) == 0 || sid_ptr.is_null() {
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "ConvertSidToStringSidW failed: {}",
                    std::io::Error::last_os_error()
                ),
            ));
        }
        let mut len = 0usize;
        while *sid_ptr.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_ptr, len));
        LocalFree(sid_ptr.cast());
        Ok(sid)
    }
}

#[cfg(windows)]
fn run_elevated_windows_helper(executable: &Path, args: &str) -> Result<(), AppError> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb: Vec<u16> = std::ffi::OsStr::new("runas")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let file: Vec<u16> = executable
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let params: Vec<u16> = std::ffi::OsStr::new(args)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;

    let launched = unsafe { ShellExecuteExW(&raw mut info) };
    if launched == 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "UAC elevation canceled by user",
            ));
        }
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to request UAC elevation: {err}"),
        ));
    }
    if info.hProcess.is_null() {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            "elevated helper process did not return a process handle",
        ));
    }
    let exit_code = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code: u32 = 1;
        let _ = GetExitCodeProcess(info.hProcess, &raw mut code);
        CloseHandle(info.hProcess);
        code
    };
    if exit_code != 0 {
        return Err(AppError::new(
            ErrorCode::PlatformFailed,
            format!("elevated helper exited with code {exit_code}"),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn install_windows_helper(
    source: &Path,
    expected_sha256: &str,
    core_source: &Path,
    core_sha256: &str,
    data_dir: &Path,
) -> Result<(), AppError> {
    let core_expected = normalize_sha256_hex(core_sha256)?;
    let _ = verify_bundle_source(&HelperBundle {
        binary: core_source.to_path_buf(),
        expected_sha256: core_expected.clone(),
    })?;
    for path in [source, core_source, data_dir] {
        let text = path.to_string_lossy();
        if !path.is_absolute() || text.chars().any(|c| c.is_control() || c == '"') {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("helper install path '{text}' contains unsupported characters"),
            ));
        }
    }
    let sid = current_windows_user_sid()?;
    let params = format!(
        "install --source \"{}\" --sha256 {} --core-source \"{}\" --core-sha256 {} --sid {} --data-dir \"{}\"",
        source.display(),
        expected_sha256,
        core_source.display(),
        core_expected,
        sid,
        data_dir.display(),
    );
    run_elevated_windows_helper(source, &params)
}

#[cfg(any(windows, test))]
fn paths_refer_to_same_file(left: &Path, right: &Path) -> bool {
    let left_resolved = fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right_resolved = fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            dunce::simplified(path)
                .to_string_lossy()
                .replace('/', "\\")
                .to_ascii_lowercase()
        };
        normalize(&left_resolved) == normalize(&right_resolved)
    }
    #[cfg(not(windows))]
    {
        left_resolved == right_resolved
    }
}

// The installed service executable cannot unlink itself on Windows.
#[cfg(any(windows, test))]
fn resolve_windows_uninstall_helper(
    layout: &HelperInstallLayout,
    resources: &Path,
) -> Result<PathBuf, AppError> {
    let bundle = discover_bundled_helper(resources)?;
    verify_bundle_source(&bundle)?;
    if paths_refer_to_same_file(&bundle.binary, &layout.helper_binary()) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Run uninstall from a separate, complete Verge package",
        ));
    }
    Ok(bundle.binary)
}

#[cfg(windows)]
fn uninstall_windows_helper(layout: &HelperInstallLayout) -> Result<(), AppError> {
    let resources = bundled_resources_directory().ok_or_else(|| {
        AppError::new(
            ErrorCode::PlatformFailed,
            "Extract the complete Verge package to uninstall the helper",
        )
    })?;
    let executable = resolve_windows_uninstall_helper(layout, &resources)?;
    run_elevated_windows_helper(&executable, "uninstall")
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        collections::VecDeque,
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;
    use verge_helper_protocol::{HelperRequest, HelperResponse, PROTOCOL_VERSION};

    impl<R: CommandRunner> MacHelperInstaller<R> {
        fn with_readiness_probe(
            mut self,
            socket_path: PathBuf,
            ready_timeout: Duration,
            poll_interval: Duration,
        ) -> Self {
            self.socket_path = Some(socket_path);
            self.ready_timeout = ready_timeout;
            self.poll_interval = poll_interval;
            self
        }
    }

    #[derive(Default)]
    struct FakeRunner {
        outputs: VecDeque<Result<String, AppError>>,
        /// 记录每次调用（含失败的），与 outputs 一一对应。
        calls: Vec<Vec<String>>,
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, program: &str, args: &[String]) -> Result<String, AppError> {
            let mut call = vec![program.to_owned()];
            call.extend_from_slice(args);
            self.calls.push(call);
            self.outputs
                .pop_front()
                .unwrap_or_else(|| Ok(String::new()))
        }
    }

    struct TestDir(PathBuf);

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    impl TestDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "vhi-{}-{}-{}",
                std::process::id(),
                nonce % 1_000_000,
                TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn layout_in(dir: &TestDir) -> HelperInstallLayout {
        HelperInstallLayout {
            install_dir: dir.0.join("PrivilegedHelperTools"),
            daemons_dir: dir.0.join("LaunchDaemons"),
        }
    }

    fn bundle_in(dir: &TestDir, bytes: &[u8]) -> HelperBundle {
        let binary = dir.0.join("verge-helper");
        fs::write(&binary, bytes).unwrap();
        HelperBundle {
            binary,
            expected_sha256: hex::encode(Sha256::digest(bytes)),
        }
    }

    fn make_installer(runner: FakeRunner, dir: &TestDir) -> MacHelperInstaller<FakeRunner> {
        MacHelperInstaller::new(runner, layout_in(dir), 501).unwrap()
    }

    fn privileged_scripts(runner: &FakeRunner) -> Vec<String> {
        runner
            .calls
            .iter()
            .map(|call| {
                if cfg!(target_os = "macos") {
                    assert_eq!(call[0], OSASCRIPT);
                    assert_eq!(call[1], "-e");
                    call[2].clone()
                } else if cfg!(target_os = "linux") {
                    assert_eq!(call[0], "pkexec");
                    assert_eq!(call[1], "/bin/sh");
                    assert_eq!(call[2], "-c");
                    call[3].clone()
                } else {
                    call.join(" ")
                }
            })
            .collect()
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn install_runs_cleanup_and_install_in_single_privileged_call() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let mut installer = make_installer(FakeRunner::default(), &dir);

        installer.install(&bundle).unwrap();

        let scripts = privileged_scripts(&installer.runner);
        assert_eq!(scripts.len(), 1);
        let install = &scripts[0];
        assert!(install.starts_with("do shell script \""));
        assert!(install.ends_with("\" with administrator privileges"));
        let layout = layout_in(&dir);
        let helper = layout.helper_binary();
        let plist = layout.daemon_plist();
        let raw_script =
            install_script(&layout, &bundle.binary, &bundle.expected_sha256, 501).unwrap();
        assert!(
            !raw_script.contains("ditto"),
            "install script must never invoke ditto"
        );
        assert!(!install.contains("ditto"));
        assert!(
            !raw_script.contains("chmod -N \"$STAGING/verge-helper\" || true"),
            "install script must not ignore chmod -N failures"
        );
        assert!(
            !raw_script.contains("chmod -N \"$STAGING/verge-helper.plist\" || true"),
            "install script must not ignore chmod -N failures on plist"
        );
        for fragment in [
            "trap 'rc=$?; [ -n \"$STAGING\" ] && /bin/rm -rf \"$STAGING\"; exit $rc' EXIT;"
                .to_owned(),
            format!("[ ! -L '{}' ]", layout.install_dir.display()),
            format!("[ ! -L '{}' ]", layout.daemons_dir.display()),
            format!("/usr/bin/stat -f '%u' '{}'", layout.install_dir.display()),
            format!("/usr/bin/stat -f '%Lp' '{}'", layout.install_dir.display()),
            format!("/usr/bin/stat -f '%u' '{}'", layout.daemons_dir.display()),
            format!("/usr/bin/stat -f '%Lp' '{}'", layout.daemons_dir.display()),
            format!(
                "[ -f '{}' ] && [ ! -L '{}' ]",
                bundle.binary.display(),
                bundle.binary.display()
            ),
            format!(
                "/usr/bin/mktemp -d '{}/.verge-install.XXXXXX'",
                layout.install_dir.display()
            ),
            "/bin/chmod 0700 \"$STAGING\"".to_owned(),
            "/bin/chmod -N \"$STAGING\"".to_owned(),
            format!(
                "/bin/cat < '{}' > \"$STAGING/verge-helper\"",
                bundle.binary.display()
            ),
            "/usr/sbin/chown root:wheel \"$STAGING/verge-helper\"".to_owned(),
            "/bin/chmod 0755 \"$STAGING/verge-helper\"".to_owned(),
            "/bin/chmod -N \"$STAGING/verge-helper\"".to_owned(),
            "[ -z \"$(/bin/ls -led \"$STAGING/verge-helper\" | /usr/bin/sed '1d')\" ]".to_owned(),
            "/usr/bin/xattr -c \"$STAGING/verge-helper\"".to_owned(),
            "/usr/bin/shasum -a 256 \"$STAGING/verge-helper\" | /usr/bin/cut -d ' ' -f 1"
                .to_owned(),
            format!("'{}'", bundle.expected_sha256),
            "/usr/bin/printf '%s\\n'".to_owned(),
            format!("<string>{HELPER_LABEL}</string>"),
            format!("<string>{HELPER_SOCKET_PATH}</string>"),
            format!("<string>{}</string>", helper.display()),
            "<string>501</string>".to_owned(),
            "> \"$STAGING/verge-helper.plist\"".to_owned(),
            "/usr/sbin/chown root:wheel \"$STAGING/verge-helper.plist\"".to_owned(),
            "/bin/chmod 0644 \"$STAGING/verge-helper.plist\"".to_owned(),
            "/bin/chmod -N \"$STAGING/verge-helper.plist\"".to_owned(),
            "[ -z \"$(/bin/ls -led \"$STAGING/verge-helper.plist\" | /usr/bin/sed '1d')\" ]"
                .to_owned(),
            format!(
                "/bin/mv -f \"$STAGING/verge-helper\" '{}'",
                helper.display()
            ),
            format!(
                "/bin/mv -f \"$STAGING/verge-helper.plist\" '{}'",
                plist.display()
            ),
            format!("(/bin/launchctl bootout system/{HELPER_LABEL} || true)"),
            format!("/bin/launchctl bootstrap system '{}'", plist.display()),
            format!("/bin/launchctl kickstart -k system/{HELPER_LABEL}"),
        ] {
            assert!(
                raw_script.contains(&fragment),
                "install script misses {fragment}"
            );
        }
        // 校验必须在暂存目录内完成，且严格先于原子 mv 发布与 launchctl 重载。
        let cat_pos = raw_script.find("/bin/cat <").unwrap();
        let chmod_pos = raw_script
            .find("/bin/chmod 0755 \"$STAGING/verge-helper\"")
            .unwrap();
        let xattr_pos = raw_script
            .find("/usr/bin/xattr -c \"$STAGING/verge-helper\"")
            .unwrap();
        let shasum_pos = raw_script.find("/usr/bin/shasum -a 256").unwrap();
        let mv_helper_pos = raw_script
            .find(&format!(
                "/bin/mv -f \"$STAGING/verge-helper\" '{}'",
                helper.display()
            ))
            .unwrap();
        let mv_plist_pos = raw_script
            .find(&format!(
                "/bin/mv -f \"$STAGING/verge-helper.plist\" '{}'",
                plist.display()
            ))
            .unwrap();
        let bootout_pos = raw_script.find("/bin/launchctl bootout").unwrap();
        let bootstrap_pos = raw_script.find("/bin/launchctl bootstrap system").unwrap();
        assert!(
            cat_pos < chmod_pos
                && chmod_pos < xattr_pos
                && xattr_pos < shasum_pos
                && shasum_pos < mv_helper_pos
                && mv_helper_pos < mv_plist_pos
                && mv_plist_pos < bootout_pos
                && bootout_pos < bootstrap_pos
        );
        // 绝不向用户可写目录写入任何暂存 plist。
        assert!(!dir.0.join("staging").exists());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn staged_install_verifies_before_atomic_publish_and_preserves_existing_files_on_failure() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = TestDir::new();
        let layout = layout_in(&dir);
        let helper = layout.helper_binary();
        let plist = layout.daemon_plist();
        let source = dir.0.join("verge-helper");
        fs::write(&source, b"authentic-helper-bytes").unwrap();
        let expected = hex::encode(Sha256::digest(b"authentic-helper-bytes"));

        let has_leftover_staging = || {
            fs::read_dir(&layout.install_dir)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .any(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".verge-install.")
                })
        };

        // 1) 匹配摘要：在私有暂存目录校验通过后原子发布二进制与 plist，且退出时清掉暂存目录。
        let ok_script = build_install_script(&layout, &source, &expected, 501, false).unwrap();
        let status = std::process::Command::new("/bin/sh")
            .args(["-c", &ok_script])
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(fs::read(&helper).unwrap(), b"authentic-helper-bytes");
        assert_eq!(
            fs::metadata(&helper).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(&plist).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let written = fs::read_to_string(&plist).unwrap();
        assert_eq!(
            written,
            daemon_plist(&helper, Path::new(HELPER_SOCKET_PATH), 501).unwrap()
        );
        assert!(!has_leftover_staging());

        // 2) 摘要不一致（模拟 TOCTOU 篡改）：立即失败且绝不覆盖或破坏已有生产二进制与 plist。
        fs::write(&source, b"tampered-helper-bytes").unwrap();
        let bad_script = build_install_script(&layout, &source, &expected, 501, false).unwrap();
        let bad_status = std::process::Command::new("/bin/sh")
            .args(["-c", &bad_script])
            .status()
            .unwrap();
        assert!(!bad_status.success());
        assert_eq!(
            fs::read(&helper).unwrap(),
            b"authentic-helper-bytes",
            "existing helper binary must remain intact on digest mismatch"
        );
        assert_eq!(
            fs::read_to_string(&plist).unwrap(),
            written,
            "existing plist must remain intact on digest mismatch"
        );
        assert!(!has_leftover_staging());

        // 3) 符号链接来源（模拟提权后被替换为 symlink）：拒绝执行且保留已有生产文件。
        let real_target = dir.0.join("symlink-target");
        fs::write(&real_target, b"authentic-helper-bytes").unwrap();
        let symlink_source = dir.0.join("verge-helper-link");
        symlink(&real_target, &symlink_source).unwrap();
        let symlink_script =
            build_install_script(&layout, &symlink_source, &expected, 501, false).unwrap();
        let symlink_status = std::process::Command::new("/bin/sh")
            .args(["-c", &symlink_script])
            .status()
            .unwrap();
        assert!(!symlink_status.success());
        assert_eq!(fs::read(&helper).unwrap(), b"authentic-helper-bytes");
        assert_eq!(fs::read_to_string(&plist).unwrap(), written);
        assert!(!has_leftover_staging());

        // 4) 目标目录被授予组写权限（0775）：拒绝安装且不破坏已有文件。
        fs::set_permissions(&layout.daemons_dir, fs::Permissions::from_mode(0o775)).unwrap();
        fs::write(&source, b"authentic-helper-bytes").unwrap();
        let writable_dir_script =
            build_install_script(&layout, &source, &expected, 501, false).unwrap();
        let writable_status = std::process::Command::new("/bin/sh")
            .args(["-c", &writable_dir_script])
            .status()
            .unwrap();
        assert!(!writable_status.success());
        assert_eq!(fs::read(&helper).unwrap(), b"authentic-helper-bytes");
        assert_eq!(fs::read_to_string(&plist).unwrap(), written);
        assert!(!has_leftover_staging());
    }

    #[test]
    fn install_rejects_symlink_source_before_any_privileged_call() {
        use std::os::unix::fs::symlink;

        let dir = TestDir::new();
        let target = dir.0.join("real-helper");
        fs::write(&target, b"verge-helper-binary").unwrap();
        let link = dir.0.join("verge-helper-symlink");
        symlink(&target, &link).unwrap();
        let bundle = HelperBundle {
            binary: link,
            expected_sha256: hex::encode(Sha256::digest(b"verge-helper-binary")),
        };
        let mut installer = make_installer(FakeRunner::default(), &dir);

        let error = installer.install(&bundle).unwrap_err();

        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(error.message.contains("symlink"));
        assert!(installer.runner.calls.is_empty());
    }

    #[test]
    fn install_rejects_a_digest_mismatch_before_any_privileged_call() {
        let dir = TestDir::new();
        let mut bundle = bundle_in(&dir, b"verge-helper-binary");
        bundle.expected_sha256 = "0".repeat(64);
        let mut installer = make_installer(FakeRunner::default(), &dir);

        let error = installer.install(&bundle).unwrap_err();

        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert!(error.message.contains("SHA-256 mismatch"));
        assert!(installer.runner.calls.is_empty());
        // 格式非法的摘要同样拒绝。
        let mut malformed = bundle_in(&dir, b"verge-helper-binary");
        malformed.expected_sha256 = "not-hex".into();
        let mut second = make_installer(FakeRunner::default(), &dir);
        assert_eq!(
            second.install(&malformed).unwrap_err().code,
            ErrorCode::ValidationFailed
        );
        assert!(second.runner.calls.is_empty());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn canceled_install_does_not_prompt_second_time() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Err(AppError::new(
            ErrorCode::PlatformFailed,
            "osascript: User canceled. (-128)",
        )));
        let mut installer = make_installer(runner, &dir);

        let error = installer.install(&bundle).unwrap_err();

        assert_eq!(error.code, ErrorCode::PermissionDenied);
        assert!(error.message.contains("User canceled"));
        let scripts = privileged_scripts(&installer.runner);
        assert_eq!(scripts.len(), 1);
    }

    #[test]
    fn failed_install_returns_error_without_second_privileged_prompt() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Err(AppError::new(
            ErrorCode::PlatformFailed,
            "install broke",
        )));
        let mut installer = make_installer(runner, &dir);

        let error = installer.install(&bundle).unwrap_err();

        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("install broke"));
        assert_eq!(privileged_scripts(&installer.runner).len(), 1);
    }

    #[test]
    fn install_waits_for_helper_socket_to_become_ready() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let socket = dir.0.join("h.sock");
        let server_socket = socket.clone();
        let server = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            let listener = UnixListener::bind(&server_socket).unwrap();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let request: HelperRequest = serde_json::from_str(&line).unwrap();
                let response = match request {
                    HelperRequest::GetCapabilities => HelperResponse::Capabilities {
                        protocol_version: PROTOCOL_VERSION,
                        helper_version: Some(BUNDLED_HELPER_VERSION.to_owned()),
                        tun_lifecycle: true,
                        tun_fd_lease: true,
                        system_proxy: true,
                        managed_core_tun: false,
                        managed_core_sha256: None,
                        managed_data_dir: None,
                    },
                    HelperRequest::Ping { protocol_version } => {
                        HelperResponse::Pong { protocol_version }
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                serde_json::to_writer(&mut stream, &response).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        let mut installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            socket.clone(),
            Duration::from_secs(2),
            Duration::from_millis(20),
        );

        installer.install(&bundle).unwrap();
        server.join().unwrap();
        assert!(socket.exists());
    }

    #[test]
    fn install_returns_error_when_helper_never_becomes_ready_within_deadline() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let missing_socket = dir.0.join("never-created.sock");
        let mut installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            missing_socket,
            Duration::from_millis(120),
            Duration::from_millis(20),
        );

        let started = Instant::now();
        let error = installer.install(&bundle).unwrap_err();
        let elapsed = started.elapsed();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("did not become ready"));
        assert!(
            elapsed < Duration::from_secs(1),
            "readiness timeout must stay strictly bounded, elapsed={elapsed:?}"
        );
    }

    #[test]
    fn install_bounds_stalled_helper_probe_and_reports_error() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let socket = dir.0.join("stalled.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            // Accept one connection and intentionally stall without replying.
            if let Ok((_stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_millis(600));
            }
        });
        let mut installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            socket,
            Duration::from_millis(200),
            Duration::from_millis(20),
        );

        let started = Instant::now();
        let error = installer.install(&bundle).unwrap_err();
        let elapsed = started.elapsed();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("did not become ready"));
        assert!(
            elapsed < Duration::from_millis(500),
            "stalled helper socket must not exceed deadline via 2s default timeout, elapsed={elapsed:?}"
        );
        server.join().unwrap();
    }

    #[test]
    fn install_returns_error_when_helper_reports_incompatible_capabilities() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");
        let socket = dir.0.join("incompat.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut line = String::new();
                        if BufReader::new(stream.try_clone().unwrap())
                            .read_line(&mut line)
                            .is_ok()
                        {
                            let response = HelperResponse::Capabilities {
                                protocol_version: PROTOCOL_VERSION,
                                helper_version: Some(BUNDLED_HELPER_VERSION.to_owned()),
                                tun_lifecycle: true,
                                tun_fd_lease: false,
                                system_proxy: true,
                                managed_core_tun: false,
                                managed_core_sha256: None,
                                managed_data_dir: None,
                            };
                            let _ = serde_json::to_writer(&mut stream, &response);
                            let _ = stream.write_all(b"\n");
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        let mut installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            socket,
            Duration::from_millis(300),
            Duration::from_millis(20),
        );

        let error = installer.install(&bundle).unwrap_err();
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("incompatible"), "{}", error.message);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn uninstall_boots_out_the_daemon_and_removes_both_files() {
        let dir = TestDir::new();
        let mut installer = make_installer(FakeRunner::default(), &dir);

        installer.uninstall().unwrap();

        let scripts = privileged_scripts(&installer.runner);
        assert_eq!(scripts.len(), 1);
        let layout = layout_in(&dir);
        assert!(scripts[0].contains(&format!("bootout system/{HELPER_LABEL}")));
        assert!(scripts[0].contains(&format!("rm -f '{}'", layout.daemon_plist().display())));
        assert!(scripts[0].contains(&format!("rm -f '{}'", layout.helper_binary().display())));
        assert!(scripts[0].contains(&format!("rm -f '{HELPER_SOCKET_PATH}'")));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn canceled_uninstall_returns_permission_denied_without_second_prompt() {
        let dir = TestDir::new();
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Err(AppError::new(
            ErrorCode::PlatformFailed,
            "osascript: User canceled. (-128)",
        )));
        let mut installer = make_installer(runner, &dir);

        let error = installer.uninstall().unwrap_err();

        assert_eq!(error.code, ErrorCode::PermissionDenied);
        assert!(error.message.contains("User canceled"));
        assert_eq!(privileged_scripts(&installer.runner).len(), 1);
    }

    #[test]
    fn failed_uninstall_returns_platform_failed_without_second_prompt() {
        let dir = TestDir::new();
        let mut runner = FakeRunner::default();
        runner.outputs.push_back(Err(AppError::new(
            ErrorCode::PlatformFailed,
            "uninstall broke",
        )));
        let mut installer = make_installer(runner, &dir);

        let error = installer.uninstall().unwrap_err();

        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("uninstall broke"));
        assert_eq!(privileged_scripts(&installer.runner).len(), 1);
    }

    #[test]
    fn paths_with_shell_metacharacters_are_rejected_before_running() {
        let dir = TestDir::new();
        let mut bundle = bundle_in(&dir, b"verge-helper-binary");
        bundle.binary = dir.0.join("evil'; shutdown -h now; 'helper");
        fs::write(&bundle.binary, b"verge-helper-binary").unwrap();
        let mut installer = make_installer(FakeRunner::default(), &dir);

        let error = installer.install(&bundle).unwrap_err();

        assert_eq!(error.code, ErrorCode::InvalidInput);
        assert!(installer.runner.calls.is_empty());
    }

    #[test]
    fn discover_bundled_helper_reads_binary_and_build_time_digest() {
        let dir = TestDir::new();
        let resources = dir.0.join("Resources");
        fs::create_dir_all(resources.join("helper")).unwrap();
        fs::write(resources.join("helper/verge-helper"), b"helper").unwrap();
        fs::write(
            resources.join("helper/verge-helper.sha256"),
            format!("{}\n", hex::encode(Sha256::digest(b"helper"))),
        )
        .unwrap();
        let bundle = discover_bundled_helper(&resources).unwrap();
        assert_eq!(bundle.binary, resources.join("helper/verge-helper"));
        assert_eq!(
            bundle.expected_sha256,
            hex::encode(Sha256::digest(b"helper"))
        );

        let missing = discover_bundled_helper(&dir.0.join("empty")).unwrap_err();
        assert_eq!(missing.code, ErrorCode::PlatformFailed);
    }

    #[test]
    fn linux_systemd_install_and_uninstall_scripts_are_single_line_and_verify_sha256() {
        let layout = HelperInstallLayout {
            install_dir: PathBuf::from("/usr/local/libexec"),
            daemons_dir: PathBuf::from("/etc/systemd/system"),
        };
        let digest = "a".repeat(64);
        let script = linux_install_script(
            &layout,
            Path::new("/opt/verge/helper/verge-helper"),
            &digest,
            1000,
        )
        .unwrap();
        assert!(!script.contains('\n') && !script.contains('\r'));
        assert!(script.contains("sha256sum -c -"));
        assert!(script.contains("systemctl enable --now verge-helper.service"));
        assert!(script.contains("--uid 1000"));
        let uninstall = linux_uninstall_script(&layout).unwrap();
        assert!(!uninstall.contains('\n'));
        assert!(uninstall.contains("systemctl disable --now verge-helper.service"));
    }

    #[test]
    fn linux_pkexec_preserves_exit_code_126_quiet_cancel_and_failure_reasons() {
        use super::super::CommandOutput;

        #[derive(Default)]
        struct StatusRunner {
            responses: VecDeque<Result<CommandOutput, AppError>>,
            calls: Vec<Vec<String>>,
        }

        impl CommandRunner for StatusRunner {
            fn run(&mut self, _program: &str, _args: &[String]) -> Result<String, AppError> {
                unreachable!("pkexec must invoke run_status to preserve exit codes")
            }

            fn run_status(
                &mut self,
                program: &str,
                args: &[String],
            ) -> Result<CommandOutput, AppError> {
                let mut call = vec![program.to_owned()];
                call.extend_from_slice(args);
                self.calls.push(call);
                self.responses.pop_front().unwrap()
            }
        }

        let mut runner = StatusRunner::default();
        // 1) Success (exit 0)
        runner.responses.push_back(Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        }));
        run_pkexec_script(&mut runner, "install", "true").unwrap();
        assert_eq!(runner.calls[0], ["pkexec", "/bin/sh", "-c", "true"]);

        // 2) Cancel (exit 126) with empty stderr (e.g. non-English or silent polkit cancel)
        runner.responses.push_back(Ok(CommandOutput {
            exit_code: Some(126),
            stdout: String::new(),
            stderr: String::new(),
        }));
        let cancel_empty = run_pkexec_script(&mut runner, "install", "true").unwrap_err();
        assert_eq!(cancel_empty.code, ErrorCode::PermissionDenied);
        assert!(cancel_empty.message.contains("126"));
        assert!(crate::ui::is_helper_user_canceled(
            &crate::ui::UiRequest::Profile(crate::domain::AppCommand::InstallHelper),
            &cancel_empty,
        ));

        // 3) Cancel (exit 126) with localized stderr on uninstall
        runner.responses.push_back(Ok(CommandOutput {
            exit_code: Some(126),
            stdout: String::new(),
            stderr: "Error executing command as another user: 请求已取消\n".into(),
        }));
        let cancel_localized = run_pkexec_script(&mut runner, "uninstall", "true").unwrap_err();
        assert_eq!(cancel_localized.code, ErrorCode::PermissionDenied);
        assert!(cancel_localized.message.contains("126"));
        assert!(crate::ui::is_helper_user_canceled(
            &crate::ui::UiRequest::Profile(crate::domain::AppCommand::UninstallHelper),
            &cancel_localized,
        ));

        // 4) Auth failure (exit 127) must NOT be treated as user cancel and preserves code + stderr
        runner.responses.push_back(Ok(CommandOutput {
            exit_code: Some(127),
            stdout: String::new(),
            stderr: "Error executing command as another user: Not authorized\n".into(),
        }));
        let auth_failed = run_pkexec_script(&mut runner, "install", "true").unwrap_err();
        assert_eq!(auth_failed.code, ErrorCode::PlatformFailed);
        assert!(auth_failed.message.contains("127"));
        assert!(auth_failed.message.contains("Not authorized"));
        assert!(!crate::ui::is_helper_user_canceled(
            &crate::ui::UiRequest::Profile(crate::domain::AppCommand::InstallHelper),
            &auth_failed,
        ));

        // 5) Script failure (exit 1) preserves exit code and stderr reason
        runner.responses.push_back(Ok(CommandOutput {
            exit_code: Some(1),
            stdout: String::new(),
            stderr: "Failed to enable unit: Unit file verge-helper.service does not exist\n".into(),
        }));
        let script_failed = run_pkexec_script(&mut runner, "install", "true").unwrap_err();
        assert_eq!(script_failed.code, ErrorCode::PlatformFailed);
        assert!(script_failed.message.contains("code 1"));
        assert!(script_failed.message.contains("Failed to enable unit"));

        // 6) Missing pkexec binary preserves spawn error
        runner.responses.push_back(Err(AppError::new(
            ErrorCode::PlatformFailed,
            "No such file or directory (os error 2)",
        )));
        let missing = run_pkexec_script(&mut runner, "install", "true").unwrap_err();
        assert_eq!(missing.code, ErrorCode::PlatformFailed);
        assert!(missing.message.contains("pkexec"));
        assert!(missing.message.contains("No such file or directory"));
    }

    #[test]
    fn install_waits_for_upgraded_helper_version_and_rejects_stale_older_version() {
        let dir = TestDir::new();
        let bundle = bundle_in(&dir, b"verge-helper-binary");

        // Case 1: First probe sees older version 0.0.9, second sees BUNDLED_HELPER_VERSION -> Ready.
        let socket = dir.0.join("upgrade-ok.sock");
        let server_socket = socket.clone();
        let server = std::thread::spawn(move || {
            let listener = UnixListener::bind(&server_socket).unwrap();
            let mut caps_served = 0usize;
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let request: HelperRequest = serde_json::from_str(&line).unwrap();
                let response = match request {
                    HelperRequest::GetCapabilities => {
                        caps_served += 1;
                        let version = if caps_served == 1 {
                            "0.0.9"
                        } else {
                            BUNDLED_HELPER_VERSION
                        };
                        HelperResponse::Capabilities {
                            protocol_version: PROTOCOL_VERSION,
                            helper_version: Some(version.to_owned()),
                            tun_lifecycle: true,
                            tun_fd_lease: true,
                            system_proxy: true,
                            managed_core_tun: false,
                            managed_core_sha256: None,
                            managed_data_dir: None,
                        }
                    }
                    HelperRequest::Ping { protocol_version } => {
                        HelperResponse::Pong { protocol_version }
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                serde_json::to_writer(&mut stream, &response).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        let mut installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            socket,
            Duration::from_secs(2),
            Duration::from_millis(20),
        );
        installer.install(&bundle).unwrap();
        server.join().unwrap();

        // Case 2: Helper keeps reporting older version past deadline -> fails with version detail.
        let stale_socket = dir.0.join("upgrade-stale.sock");
        let listener = UnixListener::bind(&stale_socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_flag = stop.clone();
        let stale_server = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut line = String::new();
                        if BufReader::new(stream.try_clone().unwrap())
                            .read_line(&mut line)
                            .is_ok()
                        {
                            let response = HelperResponse::Capabilities {
                                protocol_version: PROTOCOL_VERSION,
                                helper_version: Some("0.0.9".into()),
                                tun_lifecycle: true,
                                tun_fd_lease: true,
                                system_proxy: true,
                                managed_core_tun: false,
                                managed_core_sha256: None,
                                managed_data_dir: None,
                            };
                            let _ = serde_json::to_writer(&mut stream, &response);
                            let _ = stream.write_all(b"\n");
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        let mut stale_installer = make_installer(FakeRunner::default(), &dir).with_readiness_probe(
            stale_socket,
            Duration::from_millis(300),
            Duration::from_millis(20),
        );
        let error = stale_installer.install(&bundle).unwrap_err();
        stop.store(true, Ordering::Relaxed);
        stale_server.join().unwrap();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(error.message.contains("older than expected"));
    }

    #[test]
    fn relative_layout_is_rejected() {
        let dir = TestDir::new();
        let layout = HelperInstallLayout {
            install_dir: PathBuf::from("relative"),
            ..layout_in(&dir)
        };
        let result = MacHelperInstaller::new(FakeRunner::default(), layout, 501);
        assert_eq!(
            result.err().map(|error| error.code),
            Some(ErrorCode::InvalidInput)
        );
    }
}

#[cfg(test)]
mod windows_uninstall_tests {
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;

    struct ScratchDir(PathBuf);

    static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

    impl ScratchDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "vhi-win-uninstall-{}-{}-{}",
                std::process::id(),
                nonce % 1_000_000,
                SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_bundled_helper(resources: &Path, bytes: &[u8], digest: Option<&str>) -> PathBuf {
        let helper_dir = resources.join("helper");
        fs::create_dir_all(&helper_dir).unwrap();
        let binary = helper_dir.join(HELPER_BINARY_NAME);
        fs::write(&binary, bytes).unwrap();
        if let Some(digest) = digest {
            fs::write(
                helper_dir.join("verge-helper.sha256"),
                format!("{digest}\n"),
            )
            .unwrap();
        }
        binary
    }

    fn layout_in(dir: &Path) -> HelperInstallLayout {
        let install_dir = dir.join("installed");
        fs::create_dir_all(&install_dir).unwrap();
        HelperInstallLayout {
            install_dir: install_dir.clone(),
            daemons_dir: install_dir,
        }
    }

    #[test]
    fn prefers_verified_bundled_helper_over_installed_binary() {
        let dir = ScratchDir::new();
        let layout = layout_in(&dir.0);
        fs::write(layout.helper_binary(), b"installed-helper").unwrap();

        let resources = dir.0.join("app");
        let bundled_bytes = b"bundled-helper";
        let digest = hex::encode(Sha256::digest(bundled_bytes));
        let bundled_bin = write_bundled_helper(&resources, bundled_bytes, Some(&digest));

        let chosen = resolve_windows_uninstall_helper(&layout, &resources).unwrap();
        assert_eq!(chosen, bundled_bin);
        assert_ne!(chosen, layout.helper_binary());
    }

    #[test]
    fn rejects_unverified_bundled_helper_without_falling_back_to_installed() {
        let dir = ScratchDir::new();
        let layout = layout_in(&dir.0);
        fs::write(layout.helper_binary(), b"installed-helper").unwrap();

        // Wrong SHA-256 digest must fail with ValidationFailed.
        let bad_digest_res = dir.0.join("bad-digest");
        write_bundled_helper(&bad_digest_res, b"tampered-helper", Some(&"0".repeat(64)));
        let err = resolve_windows_uninstall_helper(&layout, &bad_digest_res).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("SHA-256 mismatch"));

        // Missing digest file must fail with PlatformFailed.
        let missing_digest_res = dir.0.join("missing-digest");
        write_bundled_helper(&missing_digest_res, b"bundled-helper", None);
        let err = resolve_windows_uninstall_helper(&layout, &missing_digest_res).unwrap_err();
        assert_eq!(err.code, ErrorCode::PlatformFailed);
        assert!(err.message.contains("digest missing"));
    }

    #[test]
    fn rejects_bundled_helper_pointing_to_installed_path() {
        let dir = ScratchDir::new();
        let resources = dir.0.join("same-root");
        let bytes = b"same-helper";
        let digest = hex::encode(Sha256::digest(bytes));
        write_bundled_helper(&resources, bytes, Some(&digest));
        let layout = HelperInstallLayout {
            install_dir: resources.join("helper"),
            daemons_dir: resources.join("helper"),
        };

        let err = resolve_windows_uninstall_helper(&layout, &resources).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("separate, complete Verge package"));
    }
}
