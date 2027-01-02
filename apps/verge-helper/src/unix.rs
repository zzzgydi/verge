#[cfg(target_os = "macos")]
#[path = "dns.rs"]
mod dns;
#[path = "lease.rs"]
mod lease;
#[cfg(target_os = "macos")]
#[path = "proxy.rs"]
mod proxy;

use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

pub use verge_helper_protocol::{
    FrameBoundaryError, HelperRequest, HelperResponse, MAX_REQUEST_BYTES, PROTOCOL_VERSION,
    SystemProxyProtocolPatch, SystemProxyServicePatch, TunConfig, validate_frame_payload,
};

pub const MAX_CONCURRENT_CONNECTIONS: usize = 16;
const MAX_REQUEST_FRAME_BYTES: usize = MAX_REQUEST_BYTES as usize;
const MAX_PAC_URL_BYTES: usize = 2048;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_WRITE_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const OPERATION_DEADLINE: Duration = Duration::from_secs(10);
#[cfg(any(target_os = "macos", target_os = "linux"))]
const COMMAND_TIMEOUT: Duration = Duration::from_secs(3);

/// Bounded concurrency limiter for IPC client connections.
#[derive(Clone, Debug)]
pub struct ConnectionLimiter {
    active: Arc<AtomicUsize>,
    max: usize,
}

/// RAII permit that releases one connection slot when dropped.
#[derive(Debug)]
pub struct ConnectionPermit {
    active: Arc<AtomicUsize>,
}

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

impl ConnectionLimiter {
    pub fn new(max: usize) -> Self {
        Self {
            active: Arc::new(AtomicUsize::new(0)),
            max,
        }
    }

    pub fn try_acquire(&self) -> Option<ConnectionPermit> {
        let mut current = self.active.load(Ordering::Acquire);
        loop {
            if current >= self.max {
                return None;
            }
            match self.active.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(ConnectionPermit {
                        active: Arc::clone(&self.active),
                    });
                }
                Err(observed) => current = observed,
            }
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }
}

/// helper 内部的结构化错误，按 code 映射为协议 Error 响应。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelperFailure {
    pub code: &'static str,
    pub message: String,
}

impl HelperFailure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// TUN 生命周期后端抽象：真实实现只在 helper 进程内以 root 运行，
/// 测试注入 fake，不触达真实系统。
pub trait TunBackend: Send {
    /// 当前进程是否真的能执行 TUN 特权操作（用于如实上报 Capabilities）。
    fn tun_lifecycle_supported(&self) -> bool;
    fn tun_fd_lease_supported(&self) -> bool {
        false
    }
    fn system_proxy_supported(&self) -> bool {
        false
    }
    fn descriptor(&self, _device: &str) -> Result<std::os::fd::OwnedFd, HelperFailure> {
        Err(HelperFailure::new(
            "tun_unsupported",
            "Descriptor leases unavailable",
        ))
    }
    fn dns_session(&self, _device: &str) -> Result<Box<dyn std::any::Any>, HelperFailure> {
        Ok(Box::new(()))
    }
    fn activate(&mut self, _device: &str, _ipv6: bool) -> Result<(), HelperFailure> {
        Err(HelperFailure::new(
            "tun_unsupported",
            "Descriptor leases unavailable",
        ))
    }
    /// 创建并配置绑定到唯一 `lease_id` 的 utun 设备。
    fn create_lease(
        &mut self,
        _lease_id: u64,
        config: &ValidatedTun,
    ) -> Result<String, HelperFailure> {
        self.enable_tun(config)
    }
    /// 仅当 `(lease_id, device)` 仍为当前活跃租约时复制 utun 描述符。
    fn lease_descriptor(
        &self,
        _lease_id: u64,
        device: &str,
    ) -> Result<std::os::fd::OwnedFd, HelperFailure> {
        self.descriptor(device)
    }
    /// 仅当 `(lease_id, device)` 仍为当前活跃租约时建立临时 DNS 会话。
    fn lease_dns_session(
        &self,
        _lease_id: u64,
        device: &str,
    ) -> Result<Box<dyn std::any::Any>, HelperFailure> {
        self.dns_session(device)
    }
    /// 仅当 `(lease_id, device)` 仍为当前活跃租约时激活路由。
    fn activate_lease(
        &mut self,
        _lease_id: u64,
        device: &str,
        ipv6: bool,
    ) -> Result<(), HelperFailure> {
        self.activate(device, ipv6)
    }
    #[cfg(target_os = "macos")]
    fn refresh_lease_routes(
        &mut self,
        _lease_id: u64,
        _device: &str,
        _ipv6: bool,
    ) -> Result<(), HelperFailure> {
        Err(HelperFailure::new(
            "tun_unsupported",
            "Cannot refresh TUN routes",
        ))
    }
    /// 仅当 `(lease_id, device)` 仍为当前活跃租约时拆除设备。
    fn release_lease(&mut self, _lease_id: u64, device: &str) -> Result<(), HelperFailure> {
        self.disable_tun(Some(device))
    }
    /// 创建并配置 utun 设备，返回实际设备名（如 `utun4`）。
    /// 入参已在校验入口完成逐字段校验。
    fn enable_tun(&mut self, config: &ValidatedTun) -> Result<String, HelperFailure>;
    /// 拆除指定设备；None 表示拆除本进程管理的全部设备。
    fn disable_tun(&mut self, device: Option<&str>) -> Result<(), HelperFailure>;
    /// 在单次原子事务中应用多个网络服务的系统代理配置。
    fn apply_system_proxy(
        &mut self,
        _services: &[SystemProxyServicePatch],
        _deadline: Instant,
    ) -> Result<(), HelperFailure> {
        Err(HelperFailure::new(
            "system_proxy_unsupported",
            "System proxy atomic apply unavailable",
        ))
    }
}

pub type SharedTunBackend = Arc<Mutex<dyn TunBackend>>;

pub fn shared_tun_backend(backend: impl TunBackend + 'static) -> SharedTunBackend {
    Arc::new(Mutex::new(backend))
}

pub fn serve_connection(
    stream: UnixStream,
    allowed_uid: u32,
    tun: &SharedTunBackend,
) -> std::io::Result<()> {
    serve_connection_with_timeouts(
        stream,
        allowed_uid,
        tun,
        REQUEST_READ_TIMEOUT,
        OPERATION_DEADLINE,
    )
}

enum FrameReadError {
    TimedOut,
    Boundary(FrameBoundaryError),
}

fn read_request_frame(
    stream: &mut UnixStream,
    deadline: Instant,
) -> std::io::Result<Result<Vec<u8>, FrameReadError>> {
    let mut buffer = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(Err(FrameReadError::TimedOut));
        }
        stream.set_read_timeout(Some(remaining))?;
        match stream.read(&mut byte) {
            Ok(0) => {
                return Ok(Err(FrameReadError::Boundary(
                    FrameBoundaryError::MissingNewline,
                )));
            }
            Ok(_) => {
                buffer.push(byte[0]);
                if byte[0] == b'\n' {
                    return Ok(Ok(buffer));
                }
                if buffer.len() >= MAX_REQUEST_FRAME_BYTES {
                    return Ok(Err(FrameReadError::Boundary(FrameBoundaryError::TooLarge)));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(Err(FrameReadError::TimedOut));
            }
            Err(error) => return Err(error),
        }
    }
}

fn serve_connection_with_timeouts(
    mut stream: UnixStream,
    allowed_uid: u32,
    tun: &SharedTunBackend,
    read_timeout: Duration,
    operation_timeout: Duration,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(read_timeout))?;
    stream.set_write_timeout(Some(REQUEST_WRITE_TIMEOUT))?;
    let peer_uid = peer_uid(&stream)?;
    if peer_uid != allowed_uid && peer_uid != 0 {
        return write_response(
            &mut stream,
            &HelperResponse::Error {
                code: "unauthorized_peer".into(),
                message: "peer uid is not authorized".into(),
            },
        );
    }
    let started = Instant::now();
    let read_deadline = started + read_timeout;
    let operation_deadline = started + operation_timeout;
    let raw_frame = match read_request_frame(&mut stream, read_deadline)? {
        Ok(frame) => frame,
        Err(FrameReadError::TimedOut) => {
            return write_response(
                &mut stream,
                &HelperResponse::Error {
                    code: "request_timeout".into(),
                    message: "request read timed out".into(),
                },
            );
        }
        Err(FrameReadError::Boundary(error)) => {
            return write_response(
                &mut stream,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                },
            );
        }
    };
    let payload = match validate_frame_payload(&raw_frame) {
        Ok(payload) => payload,
        Err(error) => {
            return write_response(
                &mut stream,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                },
            );
        }
    };
    let request = match serde_json::from_str::<HelperRequest>(payload) {
        Ok(request) => request,
        Err(error) => {
            return write_response(
                &mut stream,
                &HelperResponse::Error {
                    code: "invalid_request".into(),
                    message: error.to_string(),
                },
            );
        }
    };
    if let HelperRequest::LeaseTun { ipv6 } = request {
        return lease::serve_with_timeout(stream, tun, ipv6, operation_timeout);
    }
    let deadline = if matches!(request, HelperRequest::ApplySystemProxy { .. }) {
        operation_deadline.min(started + verge_helper_protocol::SYSTEM_PROXY_LOCK_BUDGET)
    } else {
        operation_deadline
    };
    let response = handle_request(request, tun, deadline);
    write_response(&mut stream, &response)
}

fn handle_request(
    request: HelperRequest,
    tun: &SharedTunBackend,
    deadline: Instant,
) -> HelperResponse {
    match request {
        HelperRequest::Ping { protocol_version } if protocol_version == PROTOCOL_VERSION => {
            HelperResponse::Pong { protocol_version }
        }
        HelperRequest::Ping { .. } => HelperResponse::Error {
            code: "protocol_mismatch".into(),
            message: format!("helper protocol version is {PROTOCOL_VERSION}"),
        },
        HelperRequest::GetCapabilities => match try_lock_tun_until(tun, deadline) {
            Ok(backend) => HelperResponse::Capabilities {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some(crate::HELPER_VERSION.to_owned()),
                tun_lifecycle: backend.tun_lifecycle_supported(),
                tun_fd_lease: backend.tun_fd_lease_supported(),
                system_proxy: backend.system_proxy_supported(),
                managed_core_tun: false,
                managed_core_sha256: None,
                managed_data_dir: None,
            },
            Err(failure) => failure_response(failure),
        },
        HelperRequest::LeaseTun { .. } => unreachable!("handled by lease connection"),
        HelperRequest::DisableTun { device } => {
            let result = match &device {
                Some(device) => parse_utun_unit(device)
                    .map(|_| ())
                    .and_then(|()| try_lock_tun_until(tun, deadline)?.disable_tun(Some(device))),
                None => try_lock_tun_until(tun, deadline)
                    .and_then(|mut backend| backend.disable_tun(None)),
            };
            match result {
                Ok(()) => HelperResponse::TunDisabled,
                Err(failure) => failure_response(failure),
            }
        }
        HelperRequest::StartCore { .. } | HelperRequest::StopCore => HelperResponse::Error {
            code: "managed_core_unsupported".into(),
            message: "Managed elevated core is only used on Windows".into(),
        },
        HelperRequest::ApplySystemProxy { services } => {
            match validate_proxy_patches(&services)
                .map_err(|message| HelperFailure::new("invalid_proxy_config", message))
                .and_then(|()| {
                    try_lock_tun_until(tun, deadline)?.apply_system_proxy(&services, deadline)
                }) {
                Ok(()) => HelperResponse::SystemProxyApplied,
                Err(failure) => failure_response(failure),
            }
        }
    }
}

#[cfg(test)]
fn lock_tun(tun: &SharedTunBackend) -> MutexGuard<'_, dyn TunBackend + 'static> {
    tun.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn try_lock_tun_until(
    tun: &SharedTunBackend,
    deadline: Instant,
) -> Result<MutexGuard<'_, dyn TunBackend + 'static>, HelperFailure> {
    loop {
        match tun.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(HelperFailure::new(
                        "request_timeout",
                        "helper backend lock timed out",
                    ));
                }
                std::thread::sleep(Duration::from_millis(5).min(remaining));
            }
        }
    }
}

fn failure_response(failure: HelperFailure) -> HelperResponse {
    HelperResponse::Error {
        code: failure.code.into(),
        message: failure.message,
    }
}

/// 校验过的 TUN 参数：IP/掩码/路由均已解析为结构化值，设备名限定 `utunN`。
/// 校验只在 serve 入口做一次，后端直接消费结构化结果。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedTun {
    unit: Option<u32>,
    address: Ipv4Addr,
    netmask: Ipv4Addr,
    ipv6: bool,
    mtu: u16,
    routes: Vec<(Ipv4Addr, u8)>,
}

fn validated_failure(message: String) -> HelperFailure {
    HelperFailure::new("invalid_tun_config", message)
}

/// 设备名只接受 `utunN`（0..=255），杜绝注入 ifconfig/route 的其它接口。
fn parse_utun_unit(device: &str) -> Result<u32, HelperFailure> {
    let invalid = || {
        HelperFailure::new(
            "invalid_tun_config",
            format!("device must be a utun interface, got '{device}'"),
        )
    };
    let unit = device
        .strip_prefix("utun")
        .ok_or_else(invalid)?
        .parse::<u32>()
        .map_err(|_| invalid())?;
    if unit > 255 {
        return Err(HelperFailure::new(
            "invalid_tun_config",
            format!("utun unit {unit} is out of range"),
        ));
    }
    Ok(unit)
}

fn validate_tun_config(config: &TunConfig, ipv6: bool) -> Result<ValidatedTun, String> {
    let unit = config
        .device
        .as_deref()
        .map(|device| parse_utun_unit(device).map_err(|failure| failure.message))
        .transpose()?;
    let address = parse_ipv4("address", &config.address)?;
    if address.is_unspecified() || address.is_multicast() || address.is_broadcast() {
        return Err(format!(
            "address {} is not a usable host address",
            config.address
        ));
    }
    let netmask = parse_ipv4("netmask", &config.netmask)?;
    // 掩码必须是连续的前缀（前导 1 的个数等于 1 的总数）。
    let bits = u32::from(netmask);
    if bits.count_ones() != bits.leading_ones() {
        return Err(format!("netmask {} is not contiguous", config.netmask));
    }
    if !(576..=9_000).contains(&config.mtu) {
        return Err(format!("mtu {} is out of range (576..=9000)", config.mtu));
    }
    if config.routes.len() > 32 {
        return Err(format!("too many routes: {} (max 32)", config.routes.len()));
    }
    let mut routes = Vec::with_capacity(config.routes.len());
    for route in &config.routes {
        let Some((network, prefix)) = route.split_once('/') else {
            return Err(format!("route '{route}' must be CIDR (e.g. 198.18.0.0/16)"));
        };
        let network = parse_ipv4("route network", network)?;
        let prefix = prefix
            .parse::<u8>()
            .ok()
            .filter(|prefix| *prefix <= 32)
            .ok_or_else(|| format!("route '{route}' has an invalid prefix length"))?;
        routes.push((network, prefix));
    }
    Ok(ValidatedTun {
        unit,
        address,
        netmask,
        ipv6,
        mtu: config.mtu,
        routes,
    })
}

fn parse_ipv4(field: &str, value: &str) -> Result<Ipv4Addr, String> {
    value
        .parse::<Ipv4Addr>()
        .map_err(|_| format!("{field} '{value}' is not a valid IPv4 address"))
}

fn validate_proxy_patches(services: &[SystemProxyServicePatch]) -> Result<(), String> {
    if services.is_empty() || services.len() > 64 {
        return Err("system proxy patch must contain between 1 and 64 services".into());
    }
    for patch in services {
        if patch.service.trim().is_empty() || patch.service.chars().any(char::is_control) {
            return Err("invalid network service name".into());
        }
        for (name, protocol) in [
            ("web", &patch.web),
            ("secure_web", &patch.secure_web),
            ("socks", &patch.socks),
        ] {
            if protocol
                .host
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
                || protocol.host.starts_with('-')
            {
                return Err(format!("invalid {name} proxy host"));
            }
            if protocol.enabled && (protocol.host.is_empty() || protocol.port == 0) {
                return Err(format!(
                    "enabled {name} proxy requires non-empty host and port"
                ));
            }
            if !protocol.enabled && (!protocol.host.is_empty() != (protocol.port != 0)) {
                return Err(format!("partial disabled {name} proxy endpoint"));
            }
        }
        if let Some(url) = &patch.auto_proxy_url {
            validate_pac_url(url)?;
        } else if patch.auto_proxy_enabled {
            return Err("enabled auto proxy requires a URL".into());
        }
        for domain in &patch.bypass {
            if domain.is_empty()
                || domain.chars().any(|c| c.is_control() || c.is_whitespace())
                || domain.contains(',')
                || domain.starts_with('-')
                || domain.eq_ignore_ascii_case("Empty")
            {
                return Err("invalid proxy bypass domain".into());
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_pac_url(url: &str) -> Result<(), String> {
    if url.is_empty()
        || url.len() > MAX_PAC_URL_BYTES
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || url.starts_with('-')
    {
        return Err("invalid auto proxy URL".into());
    }
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .ok_or_else(|| "auto proxy URL must use http:// or https:// scheme".to_owned())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err("auto proxy URL has an invalid host".into());
    }
    let (host, port_text) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_host, suffix)) = after_open.split_once(']') else {
            return Err("auto proxy URL has an unclosed IPv6 host".into());
        };
        if ipv6_host.parse::<Ipv6Addr>().is_err() {
            return Err("auto proxy URL has an invalid IPv6 host".into());
        }
        let port = if suffix.is_empty() {
            None
        } else if let Some(port) = suffix.strip_prefix(':') {
            Some(port)
        } else {
            return Err("auto proxy URL has invalid characters after IPv6 host".into());
        };
        (ipv6_host, port)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err("auto proxy URL has an invalid host".into());
        }
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => {
                if port.contains(':') {
                    return Err("auto proxy URL has an invalid host or port".into());
                }
                (host, Some(port))
            }
            None => (authority, None),
        };
        validate_pac_hostname(host)?;
        (host, port)
    };
    if host.is_empty() {
        return Err("auto proxy URL requires a non-empty host".into());
    }
    if let Some(port_text) = port_text {
        if port_text.is_empty() || !port_text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("auto proxy URL has an invalid port".into());
        }
        let port = port_text
            .parse::<u16>()
            .map_err(|_| "auto proxy URL port is out of range".to_owned())?;
        if port == 0 {
            return Err("auto proxy URL port must be non-zero".into());
        }
    }
    Ok(())
}

fn validate_pac_hostname(host: &str) -> Result<(), String> {
    if host.is_empty() || host.len() > 253 {
        return Err("auto proxy URL requires a valid host".into());
    }
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return host
            .parse::<Ipv4Addr>()
            .map(|_| ())
            .map_err(|_| "auto proxy URL has an invalid IPv4 host".to_owned());
    }
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("auto proxy URL has an invalid hostname".into());
        }
    }
    Ok(())
}

/// macOS 真实后端：以 PF_SYSTEM/SYSPROTO_CONTROL 创建 utun（需要 root），
/// 再用参数校验过的固定 ifconfig/route 命令集完成配置。
/// 只管理本进程创建的设备；进程持有的 fd 关闭即销毁设备。
#[derive(Default)]
pub struct MacTun {
    devices: HashMap<String, TunDevice>,
    // Only one device can be active. Physical routes may outlive its fd
    // when deletion fails, so retain ownership until cleanup is verified.
    scoped_routes: Vec<lease::MacScopedRoute>,
}

struct TunDevice {
    lease_id: Option<u64>,
    fd: i32,
    routes: Vec<(String, bool)>,
}

impl Drop for TunDevice {
    fn drop(&mut self) {
        // SAFETY: fd 来自本对象拥有的 socket；HashMap 唯一所有权保证只 close 一次。
        unsafe { libc::close(self.fd) };
    }
}

impl MacTun {
    /// Recover static uplink routes left behind by a previous service process.
    #[cfg(target_os = "macos")]
    pub fn recover_routes(&mut self) -> Result<(), HelperFailure> {
        lease::recover_scoped_routes(&mut self.scoped_routes)
    }

    /// Called only during service termination, including launchctl bootout.
    #[cfg(target_os = "macos")]
    pub fn shutdown_routes(&mut self) -> Result<(), HelperFailure> {
        let result = match self.devices.keys().next() {
            Some(device) => lease::deactivate(device, &mut self.scoped_routes),
            None => lease::clear_scoped_routes(&mut self.scoped_routes),
        };
        self.devices.clear();
        result
    }

    fn create_device(
        &mut self,
        lease_id: Option<u64>,
        config: &ValidatedTun,
    ) -> Result<String, HelperFailure> {
        if !self.devices.is_empty() {
            return Err(HelperFailure::new(
                "tun_conflict",
                "A Verge TUN device is already active",
            ));
        }
        #[cfg(target_os = "macos")]
        self.recover_routes()?;
        let created = create_utun(config.unit)?;
        if self.devices.contains_key(&created.name) {
            return Err(HelperFailure::new(
                "tun_conflict",
                format!(
                    "device '{}' is already managed by this helper",
                    created.name
                ),
            ));
        }
        if let Err(failure) = configure_utun(&created.name, config) {
            // 配置失败：drop 关闭 fd，销毁刚创建的设备，不留半成品。
            drop(created.into_device(lease_id));
            return Err(failure);
        }
        let name = created.name.clone();
        self.devices
            .insert(name.clone(), created.into_device(lease_id));
        Ok(name)
    }

    fn verify_lease_owner(&self, lease_id: u64, device: &str) -> Result<&TunDevice, HelperFailure> {
        let state = self
            .devices
            .get(device)
            .ok_or_else(|| HelperFailure::new("tun_not_managed", "Unknown lease"))?;
        if state.lease_id != Some(lease_id) {
            return Err(HelperFailure::new(
                "tun_not_managed",
                "Lease does not own this TUN device",
            ));
        }
        Ok(state)
    }
}

impl TunBackend for MacTun {
    fn tun_fd_lease_supported(&self) -> bool {
        self.tun_lifecycle_supported()
    }
    fn system_proxy_supported(&self) -> bool {
        cfg!(target_os = "macos") && current_uid() == 0
    }
    fn tun_lifecycle_supported(&self) -> bool {
        // utun / /dev/net/tun creation requires root; report false when unprivileged.
        cfg!(any(target_os = "macos", target_os = "linux")) && current_uid() == 0
    }

    fn create_lease(
        &mut self,
        lease_id: u64,
        config: &ValidatedTun,
    ) -> Result<String, HelperFailure> {
        self.create_device(Some(lease_id), config)
    }

    fn enable_tun(&mut self, config: &ValidatedTun) -> Result<String, HelperFailure> {
        self.create_device(None, config)
    }

    fn lease_dns_session(
        &self,
        lease_id: u64,
        device: &str,
    ) -> Result<Box<dyn std::any::Any>, HelperFailure> {
        self.verify_lease_owner(lease_id, device)?;
        #[cfg(target_os = "macos")]
        {
            Ok(Box::new(dns::DnsLease::activate(device, lease_id)?))
        }
        #[cfg(target_os = "linux")]
        {
            let _ = lease_id;
            Ok(Box::new(LinuxDnsLease::activate(device)?))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (lease_id, device);
            Err(HelperFailure::new(
                "tun_unsupported",
                "unsupported platform",
            ))
        }
    }

    fn dns_session(&self, device: &str) -> Result<Box<dyn std::any::Any>, HelperFailure> {
        #[cfg(target_os = "macos")]
        {
            Ok(Box::new(dns::DnsLease::activate(device, 0)?))
        }
        #[cfg(target_os = "linux")]
        {
            Ok(Box::new(LinuxDnsLease::activate(device)?))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = device;
            Err(HelperFailure::new(
                "tun_unsupported",
                "unsupported platform",
            ))
        }
    }

    fn lease_descriptor(
        &self,
        lease_id: u64,
        device: &str,
    ) -> Result<std::os::fd::OwnedFd, HelperFailure> {
        use std::os::fd::BorrowedFd;
        let state = self.verify_lease_owner(lease_id, device)?;
        // SAFETY: the stored device owns this descriptor throughout cloning.
        unsafe { BorrowedFd::borrow_raw(state.fd) }
            .try_clone_to_owned()
            .map_err(|_| HelperFailure::new("tun_fd_failed", "Cannot duplicate TUN descriptor"))
    }

    fn descriptor(&self, device: &str) -> Result<std::os::fd::OwnedFd, HelperFailure> {
        use std::os::fd::BorrowedFd;
        let device = self
            .devices
            .get(device)
            .ok_or_else(|| HelperFailure::new("tun_not_managed", "Unknown lease"))?;
        // SAFETY: the stored device owns this descriptor throughout cloning.
        unsafe { BorrowedFd::borrow_raw(device.fd) }
            .try_clone_to_owned()
            .map_err(|_| HelperFailure::new("tun_fd_failed", "Cannot duplicate TUN descriptor"))
    }

    fn activate_lease(
        &mut self,
        lease_id: u64,
        device: &str,
        ipv6: bool,
    ) -> Result<(), HelperFailure> {
        self.verify_lease_owner(lease_id, device)?;
        self.activate(device, ipv6)
    }

    fn activate(&mut self, device: &str, ipv6: bool) -> Result<(), HelperFailure> {
        let state = self
            .devices
            .get_mut(device)
            .ok_or_else(|| HelperFailure::new("tun_not_managed", "Unknown lease"))?;
        lease::activate(device, ipv6, &mut state.routes, &mut self.scoped_routes)
    }

    #[cfg(target_os = "macos")]
    fn refresh_lease_routes(
        &mut self,
        lease_id: u64,
        device: &str,
        ipv6: bool,
    ) -> Result<(), HelperFailure> {
        self.verify_lease_owner(lease_id, device)?;
        lease::refresh_scoped_routes(device, ipv6, &mut self.scoped_routes)
    }

    fn release_lease(&mut self, lease_id: u64, device: &str) -> Result<(), HelperFailure> {
        self.verify_lease_owner(lease_id, device)?;
        let owned = self.devices.remove(device).ok_or_else(|| {
            HelperFailure::new("tun_not_managed", "Device is not managed by this helper")
        })?;
        let result = lease::deactivate(device, &mut self.scoped_routes);
        drop(owned);
        result
    }

    fn disable_tun(&mut self, device: Option<&str>) -> Result<(), HelperFailure> {
        match device {
            Some(name) => {
                let state = self.devices.get(name).ok_or_else(|| {
                    HelperFailure::new("tun_not_managed", "Device is not managed by this helper")
                })?;
                if state.lease_id.is_some() {
                    return Err(HelperFailure::new(
                        "tun_lease_active",
                        "Active TUN lease is owned by its lease connection and cannot be disabled externally",
                    ));
                }
                let device = self.devices.remove(name).ok_or_else(|| {
                    HelperFailure::new("tun_not_managed", "Device is not managed by this helper")
                })?;
                // Always close our descriptor, even if bringing the interface down fails.
                // Interface routes disappear when its last descriptor closes. Never issue
                // a destination-only delete which could remove another VPN's route.
                let result = lease::deactivate(name, &mut self.scoped_routes);
                drop(device);
                result
            }
            None => {
                let mut has_active_lease = false;
                let mut non_leased = Vec::new();
                for (name, state) in &self.devices {
                    if state.lease_id.is_some() {
                        has_active_lease = true;
                    } else {
                        non_leased.push(name.clone());
                    }
                }
                let mut failure = None;
                for name in non_leased {
                    if let Err(error) = self.disable_tun(Some(&name)) {
                        failure = Some(error);
                    }
                }
                if has_active_lease {
                    return Err(HelperFailure::new(
                        "tun_lease_active",
                        "Active TUN lease is owned by its lease connection and cannot be disabled externally",
                    ));
                }
                failure.map_or(Ok(()), Err)
            }
        }
    }
    fn apply_system_proxy(
        &mut self,
        services: &[SystemProxyServicePatch],
        deadline: Instant,
    ) -> Result<(), HelperFailure> {
        #[cfg(target_os = "macos")]
        {
            proxy::apply(services, deadline)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (services, deadline);
            Err(HelperFailure::new("system_proxy_unsupported", "macOS only"))
        }
    }
}

struct CreatedUtun {
    fd: i32,
    name: String,
}

impl CreatedUtun {
    fn into_device(self, lease_id: Option<u64>) -> TunDevice {
        TunDevice {
            lease_id,
            fd: self.fd,
            routes: Vec::new(),
        }
    }
}

#[cfg(target_os = "macos")]
fn create_utun(unit: Option<u32>) -> Result<CreatedUtun, HelperFailure> {
    const PF_SYSTEM: i32 = 32;
    const SYSPROTO_CONTROL: i32 = 2;
    const AF_SYSTEM: u8 = 32;
    const AF_SYS_CONTROL: u16 = 2;
    // CTLIOCGINFO = _IOWR('N', 3, struct ctl_info)，sizeof(ctl_info) = 4 + 96 = 100。
    const CTLIOCGINFO: libc::c_ulong = 0xC064_4E03;
    const UTUN_OPT_IFNAME: i32 = 2;
    const UTUN_CONTROL_NAME: &[u8] = b"com.apple.net.utun_control\0";

    #[repr(C)]
    struct CtlInfo {
        ctl_id: u32,
        ctl_name: [libc::c_char; 96],
    }

    #[repr(C)]
    struct SockaddrCtl {
        sc_len: u8,
        sc_family: u8,
        ss_sysaddr: u16,
        sc_id: u32,
        sc_unit: u32,
        sc_reserved: [u32; 5],
    }

    // SAFETY: 参数均为合法常量；返回 fd 由本函数全权管理（失败路径立即 close）。
    let fd = unsafe { libc::socket(PF_SYSTEM, libc::SOCK_DGRAM, SYSPROTO_CONTROL) };
    if fd < 0 {
        return Err(HelperFailure::new(
            "tun_create_failed",
            format!(
                "utun control socket failed: {}",
                std::io::Error::last_os_error()
            ),
        ));
    }
    // SAFETY: fd is owned and valid. Child commands must not retain this device.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        unsafe { libc::close(fd) };
        return Err(HelperFailure::new(
            "tun_create_failed",
            "Cannot protect TUN descriptor",
        ));
    }
    let cleanup = |fd: i32| {
        // SAFETY: fd 有效且仅此一处关闭。
        unsafe { libc::close(fd) };
    };

    let mut info = CtlInfo {
        ctl_id: 0,
        ctl_name: [0; 96],
    };
    // SAFETY: c_char 与 u8 等宽；源串带 NUL 结尾且长度 <= 96。
    info.ctl_name[..UTUN_CONTROL_NAME.len()]
        .copy_from_slice(unsafe { &*(UTUN_CONTROL_NAME as *const [u8] as *const [libc::c_char]) });
    // SAFETY: info 是有效栈缓冲区，布局与 CTLIOCGINFO 声明的 ctl_info 一致。
    if unsafe { libc::ioctl(fd, CTLIOCGINFO, &raw mut info) } != 0 {
        let error = std::io::Error::last_os_error();
        cleanup(fd);
        return Err(HelperFailure::new(
            "tun_create_failed",
            format!("utun control lookup failed: {error}"),
        ));
    }

    let candidates: Vec<u32> = match unit {
        Some(unit) => vec![unit],
        None => (0..=255).collect(),
    };
    let mut last_error = None;
    for candidate in candidates {
        let address = SockaddrCtl {
            sc_len: size_of::<SockaddrCtl>() as u8,
            sc_family: AF_SYSTEM,
            ss_sysaddr: AF_SYS_CONTROL,
            sc_id: info.ctl_id,
            // utun 单元号从 1 开始映射（utun0 对应 sc_unit 1）。
            sc_unit: candidate + 1,
            sc_reserved: [0; 5],
        };
        // SAFETY: address 是有效栈缓冲区，长度由 size_of 明确给出。
        let connected = unsafe {
            libc::connect(
                fd,
                &raw const address as *const libc::sockaddr,
                size_of::<SockaddrCtl>() as u32,
            )
        } == 0;
        if connected {
            let mut name = [0_u8; 64];
            let mut name_len = name.len() as libc::socklen_t;
            // SAFETY: name 缓冲区与传入长度一致。
            let ok = unsafe {
                libc::getsockopt(
                    fd,
                    SYSPROTO_CONTROL,
                    UTUN_OPT_IFNAME,
                    name.as_mut_ptr().cast(),
                    &raw mut name_len,
                )
            } == 0;
            if !ok {
                let error = std::io::Error::last_os_error();
                cleanup(fd);
                return Err(HelperFailure::new(
                    "tun_create_failed",
                    format!("utun interface name lookup failed: {error}"),
                ));
            }
            let name = String::from_utf8_lossy(
                &name[..(name_len as usize).saturating_sub(1).min(name.len())],
            )
            .into_owned();
            if parse_utun_unit(&name).is_err() {
                cleanup(fd);
                return Err(HelperFailure::new(
                    "tun_create_failed",
                    format!("kernel returned an unexpected utun name '{name}'"),
                ));
            }
            return Ok(CreatedUtun { fd, name });
        }
        last_error = Some(std::io::Error::last_os_error());
        if unit.is_some() {
            break;
        }
    }
    cleanup(fd);
    Err(HelperFailure::new(
        "tun_create_failed",
        format!(
            "no usable utun unit found: {}",
            last_error
                .map(|error| error.to_string())
                .unwrap_or_else(|| "unknown error".into())
        ),
    ))
}

#[cfg(target_os = "linux")]
fn create_utun(unit: Option<u32>) -> Result<CreatedUtun, HelperFailure> {
    const IFF_TUN: u16 = 0x0001;
    const IFF_NO_PI: u16 = 0x1000;
    const TUNSETIFF: libc::c_ulong = 0x4004_54ca;
    const IFNAMSIZ: usize = 16;

    #[repr(C)]
    struct IfReq {
        name: [u8; IFNAMSIZ],
        flags: u16,
        _pad: [u8; 22],
    }

    let path = std::ffi::CString::new("/dev/net/tun").expect("static cstring");
    // SAFETY: valid NUL-terminated path with standard flags.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(HelperFailure::new(
            "tun_create_failed",
            format!(
                "cannot open /dev/net/tun: {}",
                std::io::Error::last_os_error()
            ),
        ));
    }

    let requested = match unit {
        Some(n) => format!("utun{n}"),
        None => "utun%d".to_owned(),
    };
    let mut req = IfReq {
        name: [0u8; IFNAMSIZ],
        flags: IFF_TUN | IFF_NO_PI,
        _pad: [0u8; 22],
    };
    let bytes = requested.as_bytes();
    if bytes.len() >= IFNAMSIZ {
        // SAFETY: fd is an owned open descriptor.
        unsafe { libc::close(fd) };
        return Err(HelperFailure::new(
            "invalid_tun_config",
            "TUN device name too long",
        ));
    }
    req.name[..bytes.len()].copy_from_slice(bytes);

    // SAFETY: fd is an open /dev/net/tun descriptor and req is properly aligned/sized.
    let rc = unsafe { libc::ioctl(fd, TUNSETIFF as _, &mut req) };
    if rc < 0 {
        let error = std::io::Error::last_os_error();
        // SAFETY: fd is an owned open descriptor.
        unsafe { libc::close(fd) };
        return Err(HelperFailure::new(
            "tun_create_failed",
            format!("TUNSETIFF failed: {error}"),
        ));
    }

    let end = req.name.iter().position(|&b| b == 0).unwrap_or(IFNAMSIZ);
    let name = std::str::from_utf8(&req.name[..end])
        .unwrap_or("utun0")
        .to_owned();
    Ok(CreatedUtun { fd, name })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn create_utun(_unit: Option<u32>) -> Result<CreatedUtun, HelperFailure> {
    Err(HelperFailure::new(
        "tun_unsupported",
        "TUN lifecycle is only implemented on macOS and Linux",
    ))
}

/// 用固定命令模板配置设备：ifconfig 设地址/掩码/MTU/up，route 逐条挂路由。
/// 参数全部来自 ValidatedTun（结构化值），直接 exec、不经过 shell。
#[cfg(target_os = "macos")]
fn configure_utun(device: &str, config: &ValidatedTun) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    configure_macos_addresses(device, config, |args| {
        run_fixed_until("/sbin/ifconfig", args, batch_deadline)
    })?;
    for (network, prefix) in &config.routes {
        let route = format!("{network}/{prefix}");
        lease::add_macos_route(device, &route, false, batch_deadline)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn configure_macos_addresses(
    device: &str,
    config: &ValidatedTun,
    mut ifconfig: impl FnMut(&[String]) -> Result<(), HelperFailure>,
) -> Result<(), HelperFailure> {
    ifconfig(&[
        device.to_owned(),
        "inet".into(),
        config.address.to_string(),
        config.address.to_string(),
        "netmask".into(),
        config.netmask.to_string(),
        "mtu".into(),
        config.mtu.to_string(),
        "up".into(),
    ])?;
    // Mihomo binds before it signals readiness. Only routes and DNS can wait.
    if config.ipv6 {
        ifconfig(&[
            device.into(),
            "inet6".into(),
            "fdfe:dcba:9876::1/126".into(),
            "alias".into(),
        ])?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn configure_utun(device: &str, config: &ValidatedTun) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    let prefix = u32::from(config.netmask).count_ones();
    run_fixed_until(
        "ip",
        &[
            "addr".into(),
            "replace".into(),
            format!("{}/{prefix}", config.address),
            "dev".into(),
            device.to_owned(),
        ],
        batch_deadline,
    )?;
    run_fixed_until(
        "ip",
        &[
            "link".into(),
            "set".into(),
            "dev".into(),
            device.to_owned(),
            "mtu".into(),
            config.mtu.to_string(),
            "up".into(),
        ],
        batch_deadline,
    )?;
    // Mihomo binds the IPv6 listener as soon as it receives the descriptor.
    // The point-to-point address must be usable then, before routes or DNS move.
    if config.ipv6 {
        run_fixed_until(
            "ip",
            &[
                "-6".into(),
                "addr".into(),
                "replace".into(),
                "fdfe:dcba:9876::1/126".into(),
                "dev".into(),
                device.into(),
                "nodad".into(),
            ],
            batch_deadline,
        )?;
    }
    for (network, prefix) in &config.routes {
        run_fixed_until(
            "ip",
            &[
                "route".into(),
                "replace".into(),
                format!("{network}/{prefix}"),
                "dev".into(),
                device.to_owned(),
            ],
            batch_deadline,
        )?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
struct LinuxDnsLease {
    device: String,
    configured: bool,
}

#[cfg(target_os = "linux")]
impl LinuxDnsLease {
    fn activate(device: &str) -> Result<Self, HelperFailure> {
        // Skip systemd-resolved DNS routing only when resolvectl is not installed
        // or systemd-resolved.service is explicitly inactive on this host.
        // Search PATH like the Command below does; NixOS has no /usr/bin/resolvectl.
        let installed = std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join("resolvectl").is_file())
        });
        if !installed {
            return Ok(Self {
                device: device.to_owned(),
                configured: false,
            });
        }
        match std::process::Command::new("systemctl")
            .args(["is-active", "systemd-resolved.service"])
            .output()
        {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let state = String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .to_ascii_lowercase();
                if matches!(
                    state.as_str(),
                    "inactive" | "dead" | "failed" | "unknown" | "not-found"
                ) {
                    return Ok(Self {
                        device: device.to_owned(),
                        configured: false,
                    });
                }
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(HelperFailure::new(
                    "dns_failed",
                    format!("failed to query systemd-resolved status (state={state:?}): {stderr}"),
                ));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    device: device.to_owned(),
                    configured: false,
                });
            }
            Err(err) => {
                return Err(HelperFailure::new(
                    "dns_failed",
                    format!("failed to invoke systemctl is-active: {err}"),
                ));
            }
        }

        run_fixed(
            "resolvectl",
            &["dns".into(), device.to_owned(), "198.18.0.2".into()],
        )?;
        if let Err(err) = run_fixed(
            "resolvectl",
            &["domain".into(), device.to_owned(), "~.".into()],
        ) {
            let _ = run_fixed("resolvectl", &["revert".into(), device.to_owned()]);
            return Err(err);
        }
        Ok(Self {
            device: device.to_owned(),
            configured: true,
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for LinuxDnsLease {
    fn drop(&mut self) {
        if self.configured {
            let _ = run_fixed("resolvectl", &["revert".into(), self.device.clone()]);
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn configure_utun(_device: &str, _config: &ValidatedTun) -> Result<(), HelperFailure> {
    Err(HelperFailure::new(
        "tun_unsupported",
        "TUN lifecycle is only implemented on macOS and Linux",
    ))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_fixed(program: &'static str, args: &[String]) -> Result<(), HelperFailure> {
    run_fixed_until(program, args, Instant::now() + COMMAND_TIMEOUT)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_fixed_until(
    program: &'static str,
    args: &[String],
    batch_deadline: Instant,
) -> Result<(), HelperFailure> {
    use std::process::Stdio;
    if batch_deadline
        .saturating_duration_since(Instant::now())
        .is_zero()
    {
        return Err(HelperFailure::new(
            "tun_configure_failed",
            "Network command batch timed out",
        ));
    }
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| HelperFailure::new("tun_configure_failed", "Cannot start network command"))?;
    let deadline = (Instant::now() + COMMAND_TIMEOUT).min(batch_deadline);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => {
                return Err(HelperFailure::new(
                    "tun_configure_failed",
                    format!("{program} failed"),
                ));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(HelperFailure::new(
                    "tun_configure_failed",
                    "Network command timed out or could not be reaped",
                ));
            }
        }
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

#[cfg(any(target_os = "macos", test))]
fn drain_bounded<R: Read>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(kept.len());
                if remaining > 0 {
                    let take = n.min(remaining);
                    kept.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                truncated = true;
                break;
            }
        }
    }
    (kept, truncated)
}

#[cfg(target_os = "macos")]
pub(super) fn run_fixed_output_until(
    program: &'static str,
    args: &[String],
    batch_deadline: Instant,
    max_output_bytes: usize,
) -> Result<CommandOutput, HelperFailure> {
    use std::process::Stdio;
    if batch_deadline
        .saturating_duration_since(Instant::now())
        .is_zero()
    {
        return Err(HelperFailure::new(
            "tun_configure_failed",
            "Network command batch timed out",
        ));
    }
    let mut child = std::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| HelperFailure::new("tun_configure_failed", "Cannot start network command"))?;
    let stdout_pipe = child.stdout.take().ok_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        HelperFailure::new("tun_configure_failed", "Cannot capture command stdout")
    })?;
    let stderr_pipe = child.stderr.take().ok_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        HelperFailure::new("tun_configure_failed", "Cannot capture command stderr")
    })?;
    let stdout_reader = std::thread::spawn(move || drain_bounded(stdout_pipe, max_output_bytes));
    let stderr_reader = std::thread::spawn(move || drain_bounded(stderr_pipe, max_output_bytes));
    let deadline = (Instant::now() + COMMAND_TIMEOUT).min(batch_deadline);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let (stdout_bytes, stdout_truncated) =
                    stdout_reader.join().unwrap_or_else(|_| (Vec::new(), true));
                let (stderr_bytes, stderr_truncated) =
                    stderr_reader.join().unwrap_or_else(|_| (Vec::new(), true));
                return Ok(CommandOutput {
                    success: status.success(),
                    stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
                    stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
                    stdout_truncated,
                    stderr_truncated,
                });
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(HelperFailure::new(
                    "tun_configure_failed",
                    "Network command timed out or could not be reaped",
                ));
            }
        }
    }
}

pub fn prepare_socket_path(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub fn restrict_socket(path: &Path) -> std::io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc::getuid() }
}

fn write_response(stream: &mut UnixStream, response: &HelperResponse) -> std::io::Result<()> {
    serde_json::to_writer(&mut *stream, response)?;
    stream.write_all(b"\n")?;
    stream.flush()
}

#[cfg(target_os = "macos")]
fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;

    let mut uid = 0;
    let mut gid = 0;
    // SAFETY: getpeereid writes to valid uid/gid pointers for this connected Unix socket fd.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == 0 {
        Ok(uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd;

    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` is a valid aligned `libc::ucred` buffer for `SO_PEERCRED`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    if rc == 0 {
        Ok(cred.uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_uid(_stream: &UnixStream) -> std::io::Result<u32> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "peer UID verification is not supported on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
        sync::{Arc, Mutex},
    };

    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_prepares_listener_addresses_before_descriptor_handoff() {
        for ipv6 in [false, true] {
            let config = validate_tun_config(&TunConfig::verge_default(), ipv6).unwrap();
            let mut calls = Vec::new();
            configure_macos_addresses("utun7", &config, |args| {
                calls.push(args.to_vec());
                Ok(())
            })
            .unwrap();
            assert_eq!(&calls[0][..2], ["utun7", "inet"]);
            assert_eq!(calls.len(), if ipv6 { 2 } else { 1 });
            if ipv6 {
                assert_eq!(
                    calls[1],
                    ["utun7", "inet6", "fdfe:dcba:9876::1/126", "alias"]
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_ipv6_assignment_failure_aborts_preparation() {
        let config = validate_tun_config(&TunConfig::verge_default(), true).unwrap();
        let error = configure_macos_addresses("utun7", &config, |args| {
            if args[1] == "inet6" {
                return Err(HelperFailure::new("injected", "IPv6 assignment failed"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.code, "injected");
    }

    struct FakeTun {
        supported: bool,
        calls: Arc<Mutex<Vec<String>>>,
        failure: Arc<Mutex<Option<HelperFailure>>>,
    }

    impl TunBackend for FakeTun {
        fn tun_lifecycle_supported(&self) -> bool {
            self.supported
        }

        fn enable_tun(&mut self, config: &ValidatedTun) -> Result<String, HelperFailure> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("enable:{:?}:{}", config.unit, config.address));
            match self.failure.lock().unwrap().take() {
                Some(failure) => Err(failure),
                None => Ok(config
                    .unit
                    .map(|unit| format!("utun{unit}"))
                    .unwrap_or_else(|| "utun4".into())),
            }
        }

        fn disable_tun(&mut self, device: Option<&str>) -> Result<(), HelperFailure> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("disable:{device:?}"));
            match self.failure.lock().unwrap().take() {
                Some(failure) => Err(failure),
                None => Ok(()),
            }
        }

        fn system_proxy_supported(&self) -> bool {
            self.supported
        }

        fn apply_system_proxy(
            &mut self,
            services: &[SystemProxyServicePatch],
            deadline: Instant,
        ) -> Result<(), HelperFailure> {
            assert!(
                deadline.saturating_duration_since(Instant::now())
                    <= verge_helper_protocol::SYSTEM_PROXY_LOCK_BUDGET
            );
            self.calls
                .lock()
                .unwrap()
                .push(format!("proxy:{}", services.len()));
            match self.failure.lock().unwrap().take() {
                Some(failure) => Err(failure),
                None => Ok(()),
            }
        }
    }

    struct FakeFixture {
        tun: SharedTunBackend,
        calls: Arc<Mutex<Vec<String>>>,
        failure: Arc<Mutex<Option<HelperFailure>>>,
    }

    fn fake_backend(supported: bool) -> FakeFixture {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let failure = Arc::new(Mutex::new(None));
        let tun = shared_tun_backend(FakeTun {
            supported,
            calls: calls.clone(),
            failure: failure.clone(),
        });
        FakeFixture {
            tun,
            calls,
            failure,
        }
    }

    fn exchange(
        request: &HelperRequest,
        allowed_uid: u32,
        tun: &SharedTunBackend,
    ) -> HelperResponse {
        let (mut client, server) = UnixStream::pair().unwrap();
        let tun = tun.clone();
        let handle =
            std::thread::spawn(move || serve_connection(server, allowed_uid, &tun).unwrap());
        serde_json::to_writer(&mut client, request).unwrap();
        client.write_all(b"\n").unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handle.join().unwrap();
        serde_json::from_str(&response).unwrap()
    }

    #[test]
    fn ping_negotiates_an_exact_protocol_version() {
        let fixture = fake_backend(false);
        let uid = current_uid();
        assert_eq!(
            exchange(
                &HelperRequest::Ping {
                    protocol_version: PROTOCOL_VERSION,
                },
                uid,
                &fixture.tun,
            ),
            HelperResponse::Pong {
                protocol_version: PROTOCOL_VERSION,
            }
        );
        assert!(matches!(
            exchange(
                &HelperRequest::Ping {
                    protocol_version: PROTOCOL_VERSION + 1,
                },
                uid,
                &fixture.tun,
            ),
            HelperResponse::Error { code, .. } if code == "protocol_mismatch"
        ));
    }

    #[test]
    fn capabilities_report_what_the_backend_can_actually_do() {
        let unsupported = fake_backend(false);
        let supported = fake_backend(true);
        let uid = current_uid();
        assert_eq!(
            exchange(&HelperRequest::GetCapabilities, uid, &unsupported.tun),
            HelperResponse::Capabilities {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some(crate::HELPER_VERSION.to_owned()),
                tun_lifecycle: false,
                tun_fd_lease: false,
                system_proxy: false,
                managed_core_tun: false,
                managed_core_sha256: None,
                managed_data_dir: None,
            }
        );
        assert_eq!(
            exchange(&HelperRequest::GetCapabilities, uid, &supported.tun),
            HelperResponse::Capabilities {
                protocol_version: PROTOCOL_VERSION,
                helper_version: Some(crate::HELPER_VERSION.to_owned()),
                tun_lifecycle: true,
                tun_fd_lease: false,
                system_proxy: true,
                managed_core_tun: false,
                managed_core_sha256: None,
                managed_data_dir: None,
            }
        );
    }

    #[test]
    fn system_proxy_patch_is_validated_and_dispatched() {
        let fixture = fake_backend(true);
        let uid = current_uid();
        assert!(matches!(
            exchange(
                &HelperRequest::ApplySystemProxy { services: vec![] },
                uid,
                &fixture.tun,
            ),
            HelperResponse::Error { code, .. } if code == "invalid_proxy_config"
        ));
        assert_eq!(
            exchange(
                &HelperRequest::ApplySystemProxy {
                    services: vec![SystemProxyServicePatch {
                        service: "Wi-Fi".into(),
                        web: SystemProxyProtocolPatch {
                            enabled: true,
                            host: "127.0.0.1".into(),
                            port: 7897,
                        },
                        secure_web: SystemProxyProtocolPatch {
                            enabled: true,
                            host: "127.0.0.1".into(),
                            port: 7897,
                        },
                        socks: SystemProxyProtocolPatch {
                            enabled: false,
                            host: String::new(),
                            port: 0,
                        },
                        auto_proxy_enabled: false,
                        auto_proxy_url: None,
                        bypass: vec!["localhost".into()],
                    }],
                },
                uid,
                &fixture.tun,
            ),
            HelperResponse::SystemProxyApplied
        );
        assert_eq!(fixture.calls.lock().unwrap().as_slice(), ["proxy:1"]);
    }

    #[test]
    fn disable_tun_dispatches() {
        let fixture = fake_backend(true);
        let uid = current_uid();
        assert_eq!(
            exchange(
                &HelperRequest::DisableTun { device: None },
                uid,
                &fixture.tun
            ),
            HelperResponse::TunDisabled
        );
        assert_eq!(
            fixture.calls.lock().unwrap().as_slice(),
            ["disable:None".to_owned()]
        );
    }

    #[test]
    fn invalid_tun_configs_are_rejected_before_touching_the_backend() {
        let fixture = fake_backend(true);
        let uid = current_uid();
        for config in [
            TunConfig {
                device: Some("eth0".into()),
                ..TunConfig::verge_default()
            },
            TunConfig {
                address: "999.0.0.1".into(),
                ..TunConfig::verge_default()
            },
            TunConfig {
                address: "0.0.0.0".into(),
                ..TunConfig::verge_default()
            },
            TunConfig {
                netmask: "255.0.255.0".into(),
                ..TunConfig::verge_default()
            },
            TunConfig {
                mtu: 100,
                ..TunConfig::verge_default()
            },
            TunConfig {
                routes: vec!["198.18.0.0".into()],
                ..TunConfig::verge_default()
            },
            TunConfig {
                routes: vec!["198.18.0.0/33".into()],
                ..TunConfig::verge_default()
            },
            TunConfig {
                routes: (0..33).map(|index| format!("10.0.0.{index}/32")).collect(),
                ..TunConfig::verge_default()
            },
        ] {
            assert!(
                validate_tun_config(&config, false).is_err(),
                "config must be rejected"
            );
        }
        assert!(fixture.calls.lock().unwrap().is_empty());
        assert!(matches!(
            exchange(
                &HelperRequest::DisableTun {
                    device: Some("en0".into()),
                },
                uid,
                &fixture.tun,
            ),
            HelperResponse::Error { code, .. } if code == "invalid_tun_config"
        ));
        assert!(fixture.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn backend_failures_map_to_structured_error_responses() {
        let fixture = fake_backend(true);
        *fixture.failure.lock().unwrap() = Some(HelperFailure::new(
            "tun_not_managed",
            "operation not permitted",
        ));
        assert!(fixture.calls.lock().unwrap().is_empty());
        assert!(matches!(
            exchange(
                &HelperRequest::DisableTun {
                    device: Some("utun4".into()),
                },
                current_uid(),
                &fixture.tun,
            ),
            HelperResponse::Error { code, message }
                if code == "tun_not_managed" && message == "operation not permitted"
        ));
    }

    #[test]
    fn unknown_self_update_requests_are_rejected() {
        for raw in [
            b"{\"type\":\"self_update\"}\n".as_slice(),
            b"{\"type\":\"update_helper\",\"binary\":\"/tmp/evil\"}\n".as_slice(),
        ] {
            let (mut client, server) = UnixStream::pair().unwrap();
            let fixture = fake_backend(true);
            let uid = current_uid();
            let tun = fixture.tun.clone();
            let handle = std::thread::spawn(move || serve_connection(server, uid, &tun).unwrap());
            client.write_all(raw).unwrap();
            let mut response = String::new();
            BufReader::new(client).read_line(&mut response).unwrap();
            handle.join().unwrap();
            assert!(matches!(
                serde_json::from_str::<HelperResponse>(&response).unwrap(),
                HelperResponse::Error { code, .. } if code == "invalid_request"
            ));
        }
    }

    #[test]
    fn oversized_requests_are_rejected() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let fixture = fake_backend(true);
        let uid = current_uid();
        let tun = fixture.tun.clone();
        let handle = std::thread::spawn(move || serve_connection(server, uid, &tun).unwrap());
        let oversized = format!(
            "{{\"type\":\"get_capabilities\"}}{}",
            " ".repeat(usize::try_from(MAX_REQUEST_BYTES).unwrap())
        );
        client.write_all(oversized.as_bytes()).unwrap();
        client.write_all(b"\n").unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handle.join().unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperResponse>(&response).unwrap(),
            HelperResponse::Error { code, .. } if code == "invalid_request"
        ));
    }

    #[test]
    fn truncated_request_without_newline_is_rejected() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let fixture = fake_backend(true);
        let uid = current_uid();
        let tun = fixture.tun.clone();
        let handle = std::thread::spawn(move || serve_connection(server, uid, &tun).unwrap());
        client
            .write_all(b"{\"type\":\"get_capabilities\"}")
            .unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handle.join().unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperResponse>(&response).unwrap(),
            HelperResponse::Error { code, .. } if code == "invalid_request"
        ));
    }

    #[test]
    fn slow_client_hits_total_request_read_deadline() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let fixture = fake_backend(true);
        let uid = current_uid();
        let tun = fixture.tun.clone();
        let handle = std::thread::spawn(move || {
            serve_connection_with_timeouts(
                server,
                uid,
                &tun,
                Duration::from_millis(120),
                Duration::from_millis(300),
            )
            .unwrap()
        });
        for byte in b"{\"type\":" {
            let _ = client.write_all(&[*byte]);
            std::thread::sleep(Duration::from_millis(30));
        }
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        handle.join().unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperResponse>(&response).unwrap(),
            HelperResponse::Error { code, .. } if code == "request_timeout"
        ));
    }

    #[test]
    fn contended_backend_lock_hits_operation_deadline() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let fixture = fake_backend(true);
        let uid = current_uid();
        let tun = fixture.tun.clone();
        let held_guard = fixture.tun.lock().unwrap();
        let handle = std::thread::spawn(move || {
            serve_connection_with_timeouts(
                server,
                uid,
                &tun,
                Duration::from_secs(1),
                Duration::from_millis(120),
            )
            .unwrap()
        });
        client
            .write_all(b"{\"type\":\"get_capabilities\"}\n")
            .unwrap();
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        drop(held_guard);
        handle.join().unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperResponse>(&response).unwrap(),
            HelperResponse::Error { code, .. } if code == "request_timeout"
        ));
    }

    #[test]
    fn connection_limiter_enforces_upper_bound_and_releases_on_drop() {
        let limiter = ConnectionLimiter::new(2);
        let first = limiter.try_acquire().unwrap();
        let second = limiter.try_acquire().unwrap();
        assert_eq!(limiter.active_count(), 2);
        assert!(limiter.try_acquire().is_none());
        drop(first);
        assert_eq!(limiter.active_count(), 1);
        let third = limiter.try_acquire().unwrap();
        assert_eq!(limiter.active_count(), 2);
        drop(second);
        drop(third);
        assert_eq!(limiter.active_count(), 0);
    }

    #[test]
    fn pac_url_validation_allows_only_valid_http_and_https_urls() {
        for valid in [
            "http://127.0.0.1:30000/proxy.pac",
            "http://localhost/proxy.pac",
            "https://pac.corp.example/path/proxy.pac?v=1",
            "http://[::1]:8080/proxy.pac",
            "https://[::1]/proxy.pac",
        ] {
            assert!(validate_pac_url(valid).is_ok(), "should accept {valid}");
        }
        for invalid in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/javascript,alert(1)",
            "ftp://127.0.0.1/proxy.pac",
            "http://",
            "http:///proxy.pac",
            "http://:8080/proxy.pac",
            "http://127.0.0.1:/proxy.pac",
            "http://127.0.0.1:0/proxy.pac",
            "http://127.0.0.1:70000/proxy.pac",
            "http://127.0.0.1:abc/proxy.pac",
            "http://999.0.0.1/proxy.pac",
            "http://-bad.example/proxy.pac",
            "http://bad..example/proxy.pac",
            "http://[::1]:0/proxy.pac",
            "http://[not-ipv6]/proxy.pac",
            "http://user:pass@127.0.0.1:8080/proxy.pac",
            "http://127.0.0.1 /proxy.pac",
            "http://127.0.0.1/proxy.pac\n",
            "-http://127.0.0.1/proxy.pac",
        ] {
            assert!(
                validate_pac_url(invalid).is_err(),
                "should reject {invalid}"
            );
        }
    }

    #[test]
    fn mac_tun_lease_operations_enforce_exact_lease_id_and_device_binding() {
        use std::os::fd::IntoRawFd;

        let mut backend = MacTun::default();
        let (stream1, _peer1) = UnixStream::pair().unwrap();
        backend.devices.insert(
            "utun7".into(),
            TunDevice {
                lease_id: Some(1),
                fd: stream1.into_raw_fd(),
                routes: Vec::new(),
            },
        );
        // Simulate lease 1 being replaced by lease 2 on the same utun name.
        let (stream2, _peer2) = UnixStream::pair().unwrap();
        backend.devices.insert(
            "utun7".into(),
            TunDevice {
                lease_id: Some(2),
                fd: stream2.into_raw_fd(),
                routes: Vec::new(),
            },
        );

        assert_eq!(
            backend.lease_descriptor(1, "utun7").unwrap_err().code,
            "tun_not_managed"
        );
        assert_eq!(
            backend.activate_lease(1, "utun7", false).unwrap_err().code,
            "tun_not_managed"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            backend
                .refresh_lease_routes(1, "utun7", false)
                .unwrap_err()
                .code,
            "tun_not_managed"
        );
        assert_eq!(
            backend.release_lease(1, "utun7").unwrap_err().code,
            "tun_not_managed"
        );
        // Lease 2 must still own utun7 undisturbed.
        assert!(backend.lease_descriptor(2, "utun7").is_ok());
        assert_eq!(backend.devices.get("utun7").unwrap().lease_id, Some(2));
    }

    #[test]
    fn mac_tun_backend_reports_support_only_as_root() {
        let backend = MacTun::default();
        assert_eq!(backend.tun_lifecycle_supported(), current_uid() == 0);
    }

    #[test]
    fn mac_tun_disable_rejects_devices_it_does_not_manage() {
        let mut backend = MacTun::default();
        assert_eq!(
            backend.disable_tun(Some("utun9")).unwrap_err().code,
            "tun_not_managed"
        );
        backend.disable_tun(None).unwrap();
    }

    #[test]
    fn mac_tun_disable_tun_refuses_to_tear_down_active_leased_device() {
        use std::os::fd::IntoRawFd;

        let mut backend = MacTun::default();
        let (stream, _peer) = UnixStream::pair().unwrap();
        backend.devices.insert(
            "utun7".into(),
            TunDevice {
                lease_id: Some(42),
                fd: stream.into_raw_fd(),
                routes: Vec::new(),
            },
        );

        assert_eq!(
            backend.disable_tun(Some("utun7")).unwrap_err().code,
            "tun_lease_active"
        );
        assert_eq!(
            backend.disable_tun(None).unwrap_err().code,
            "tun_lease_active"
        );
        assert_eq!(backend.devices.get("utun7").unwrap().lease_id, Some(42));
    }

    #[test]
    fn lease_tun_hits_bounded_lock_timeout_when_backend_lock_is_contended() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let fixture = fake_backend(true);
        let uid = current_uid();
        let tun = fixture.tun.clone();
        let held_guard = fixture.tun.lock().unwrap();
        let handle = std::thread::spawn(move || {
            serve_connection_with_timeouts(
                server,
                uid,
                &tun,
                Duration::from_secs(1),
                Duration::from_millis(120),
            )
            .unwrap()
        });
        client
            .write_all(b"{\"type\":\"lease_tun\",\"ipv6\":false}\n")
            .unwrap();
        assert!(
            verge_helper_protocol::descriptor::receive(&client)
                .unwrap()
                .is_none()
        );
        let mut response = String::new();
        BufReader::new(client).read_line(&mut response).unwrap();
        drop(held_guard);
        handle.join().unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperResponse>(&response).unwrap(),
            HelperResponse::Error { code, .. } if code == "request_timeout"
        ));
    }

    #[test]
    fn drain_bounded_caps_retained_bytes_and_drains_remaining_input() {
        let mut exact = std::io::Cursor::new(b"abcdef".to_vec());
        let (bytes, truncated) = drain_bounded(&mut exact, 6);
        assert_eq!(bytes, b"abcdef");
        assert!(!truncated);
        assert_eq!(exact.position(), 6);

        let mut oversized = std::io::Cursor::new(vec![b'x'; 10_000]);
        let (bytes, truncated) = drain_bounded(&mut oversized, 32);
        assert_eq!(bytes.len(), 32);
        assert!(truncated);
        assert_eq!(oversized.position(), 10_000);
    }
}
