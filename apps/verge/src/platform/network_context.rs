//! Non-blocking macOS active network context probe (`SCDynamicStore` + `SCPreferences`).
//! Never spawns subprocesses or blocks the UI thread; abstracted via trait for pure unit tests.
use crate::domain::NetworkContext;

pub trait NetworkContextProvider: Send + Sync {
    fn current(&self) -> NetworkContext;
}

#[derive(Default)]
pub struct MacNetworkContextProvider;

impl NetworkContextProvider for MacNetworkContextProvider {
    fn current(&self) -> NetworkContext {
        #[cfg(target_os = "macos")]
        {
            read_macos_network_context()
        }
        #[cfg(target_os = "linux")]
        {
            read_linux_network_context()
        }
        #[cfg(target_os = "windows")]
        {
            read_windows_network_context()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            NetworkContext::default()
        }
    }
}

fn sanitize_context_value(raw: Option<String>) -> Option<String> {
    let value = raw?.trim().to_owned();
    if value.is_empty()
        || value.eq_ignore_ascii_case("<redacted>")
        || value.chars().any(char::is_control)
    {
        return None;
    }
    Some(value)
}

/// Preserve SSID verbatim (including leading/trailing spaces) because distinct Wi-Fi
/// SSIDs can differ only by whitespace.
fn sanitize_ssid(raw: Option<String>) -> Option<String> {
    let value = raw?;
    if value.is_empty()
        || value.trim().eq_ignore_ascii_case("<redacted>")
        || value.chars().any(char::is_control)
    {
        return None;
    }
    Some(value)
}

#[cfg(target_os = "macos")]
fn read_macos_network_context() -> NetworkContext {
    use core_foundation::{
        base::{CFType, TCFType},
        dictionary::CFDictionary,
        string::CFString,
    };
    use system_configuration::{
        dynamic_store::SCDynamicStoreBuilder,
        network_configuration::SCNetworkService,
        preferences::SCPreferences,
        sys::network_configuration::{SCNetworkServiceGetName, SCNetworkServiceGetServiceID},
    };

    let Some(store) = SCDynamicStoreBuilder::new("Verge network context").build() else {
        return NetworkContext::default();
    };

    let mut primary_service_id: Option<String> = None;
    let mut primary_interface: Option<String> = None;
    for global_key in ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6"] {
        if let Some(raw_dict) = store
            .get(global_key)
            .and_then(|v| v.downcast_into::<CFDictionary>())
        {
            let dict = unsafe {
                CFDictionary::<CFString, CFType>::wrap_under_get_rule(
                    raw_dict.as_concrete_TypeRef(),
                )
            };
            if primary_service_id.is_none() {
                primary_service_id = dict
                    .find(CFString::new("PrimaryService"))
                    .and_then(|v| v.downcast::<CFString>())
                    .map(|s| s.to_string());
            }
            if primary_interface.is_none() {
                primary_interface = dict
                    .find(CFString::new("PrimaryInterface"))
                    .and_then(|v| v.downcast::<CFString>())
                    .map(|s| s.to_string());
            }
            if primary_service_id.is_some() && primary_interface.is_some() {
                break;
            }
        }
    }

    let primary_service = primary_service_id.as_deref().and_then(|target_id| {
        let name = CFString::new("Verge network context");
        let raw = unsafe {
            system_configuration::sys::preferences::SCPreferencesCreate(
                std::ptr::null(),
                name.as_concrete_TypeRef(),
                std::ptr::null(),
            )
        };
        if raw.is_null() {
            return None;
        }
        let prefs = unsafe { SCPreferences::wrap_under_create_rule(raw) };
        let services = SCNetworkService::get_services(&prefs);
        for service in services.iter() {
            let raw_id = unsafe { SCNetworkServiceGetServiceID(service.as_concrete_TypeRef()) };
            if raw_id.is_null() {
                continue;
            }
            let sid = unsafe { CFString::wrap_under_get_rule(raw_id) }.to_string();
            if sid != target_id {
                continue;
            }
            let raw_name = unsafe { SCNetworkServiceGetName(service.as_concrete_TypeRef()) };
            if raw_name.is_null() {
                return None;
            }
            return Some(unsafe { CFString::wrap_under_get_rule(raw_name) }.to_string());
        }
        None
    });

    let wifi_ssid = primary_interface.as_deref().and_then(|iface| {
        let key = format!("State:/Network/Interface/{iface}/AirPort");
        let raw_dict = store
            .get(key.as_str())
            .and_then(|v| v.downcast_into::<CFDictionary>())?;
        let dict = unsafe {
            CFDictionary::<CFString, CFType>::wrap_under_get_rule(raw_dict.as_concrete_TypeRef())
        };
        dict.find(CFString::new("SSID_STR"))
            .and_then(|v| v.downcast::<CFString>())
            .map(|s| s.to_string())
    });

    NetworkContext {
        primary_service: sanitize_context_value(primary_service),
        primary_interface: sanitize_context_value(primary_interface),
        wifi_ssid: sanitize_ssid(wifi_ssid),
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub(super) fn run_command_with_timeout(
    mut command: std::process::Command,
    timeout: std::time::Duration,
) -> Option<std::process::Output> {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn cached_wifi_ssid(
    iface: &str,
    probe: impl FnOnce() -> Option<String> + Send + 'static,
) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    struct CacheState {
        iface: String,
        ssid: Option<String>,
        at: Option<Instant>,
        refreshing: bool,
    }
    static CACHE: OnceLock<Mutex<CacheState>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new(CacheState {
            iface: String::new(),
            ssid: None,
            at: None,
            refreshing: false,
        })
    });

    let (cached, should_spawn) = {
        let mut guard = cache.lock().ok()?;
        let same_iface = guard.iface == iface;
        let fresh = same_iface
            && guard
                .at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(15));
        let cached = if same_iface { guard.ssid.clone() } else { None };
        if !fresh && !guard.refreshing {
            guard.refreshing = true;
            (cached, true)
        } else {
            (cached, false)
        }
    };

    if should_spawn {
        let iface_owned = iface.to_owned();
        let _ = std::thread::Builder::new()
            .name("verge-wifi-ssid-probe".into())
            .spawn(move || {
                let ssid = probe();
                if let Ok(mut guard) = cache.lock() {
                    guard.iface = iface_owned;
                    guard.ssid = ssid;
                    guard.at = Some(Instant::now());
                    guard.refreshing = false;
                }
            });
    }
    cached
}

#[cfg(any(target_os = "linux", test))]
fn parse_linux_proc_net_route_default_iface(content: &str) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 8 {
            continue;
        }
        let iface = cols[0];
        let dest = cols[1];
        let flags = u32::from_str_radix(cols[3], 16).unwrap_or(0);
        let metric = cols[6].parse::<u32>().unwrap_or(u32::MAX);
        let mask = cols[7];
        // Require BOTH Destination == 00000000 AND Mask == 00000000 so split TUN
        // routes (`0.0.0.0/1`, mask `00000080`) are never mistaken for the default route.
        if dest == "00000000" && mask == "00000000" && (flags & 0x1) != 0 && iface != "lo" {
            let replace = best
                .as_ref()
                .is_none_or(|(best_metric, _)| metric < *best_metric);
            if replace {
                best = Some((metric, iface.to_owned()));
            }
        }
    }
    best.map(|(_, iface)| iface)
}

#[cfg(target_os = "linux")]
fn read_linux_network_context() -> NetworkContext {
    let primary_interface = std::fs::read_to_string("/proc/net/route")
        .ok()
        .and_then(|content| parse_linux_proc_net_route_default_iface(&content));
    let wifi_ssid = primary_interface.as_deref().and_then(|iface| {
        let wireless_dir = std::path::Path::new("/sys/class/net")
            .join(iface)
            .join("wireless");
        if !wireless_dir.exists() {
            return None;
        }
        let iface_owned = iface.to_owned();
        cached_wifi_ssid(iface, move || {
            let mut cmd = std::process::Command::new("iwgetid");
            cmd.args([iface_owned.as_str(), "-r"]);
            let output = run_command_with_timeout(cmd, std::time::Duration::from_millis(1500))?;
            if !output.status.success() {
                return None;
            }
            let ssid = String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            (!ssid.is_empty()).then_some(ssid)
        })
    });
    NetworkContext {
        primary_service: sanitize_context_value(primary_interface.clone()),
        primary_interface: sanitize_context_value(primary_interface),
        wifi_ssid: sanitize_ssid(wifi_ssid),
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_netsh_ssid(output: &str, expected_adapter: Option<&str>) -> Option<String> {
    let mut current_adapter_matches = expected_adapter.is_none();
    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("Name") || key == "名称" {
            let name = value.trim();
            current_adapter_matches =
                expected_adapter.is_none_or(|expected| name.eq_ignore_ascii_case(expected));
            continue;
        }
        if current_adapter_matches
            && key.eq_ignore_ascii_case("SSID")
            && !key.eq_ignore_ascii_case("BSSID")
        {
            // Strip only the single delimiter space after ':' so SSIDs with
            // intentional leading/trailing spaces are preserved verbatim.
            let ssid = value.strip_prefix(' ').unwrap_or(value);
            if !ssid.is_empty() {
                return Some(ssid.to_owned());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn read_windows_network_context() -> NetworkContext {
    use std::os::windows::process::CommandExt as _;
    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

    const IF_OPER_STATUS_UP: i32 = 1;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_IEEE80211: u32 = 71;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let mut size: u32 = 16 * 1024;
    let mut buffer = vec![0u8; size as usize];
    let mut rc = unsafe {
        GetAdaptersAddresses(
            u32::from(AF_UNSPEC),
            GAA_FLAG_INCLUDE_GATEWAYS,
            std::ptr::null(),
            buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
            &raw mut size,
        )
    };
    if rc == ERROR_BUFFER_OVERFLOW && size > 0 && size <= 4 * 1024 * 1024 {
        buffer.resize(size as usize, 0);
        rc = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC),
                GAA_FLAG_INCLUDE_GATEWAYS,
                std::ptr::null(),
                buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                &raw mut size,
            )
        };
    }
    if rc != 0 {
        return NetworkContext::default();
    }

    let mut best: Option<(bool, u32, String, bool)> = None;
    let mut cursor = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !cursor.is_null() {
        let adapter = unsafe { &*cursor };
        cursor = adapter.Next;
        if adapter.OperStatus != IF_OPER_STATUS_UP || adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
            continue;
        }
        let has_gateway = !adapter.FirstGatewayAddress.is_null();
        let metric = adapter.Ipv4Metric.min(adapter.Ipv6Metric);
        let friendly = wide_ptr_to_string(adapter.FriendlyName);
        if friendly.is_empty() {
            continue;
        }
        let is_wifi = adapter.IfType == IF_TYPE_IEEE80211;
        let better = match &best {
            None => true,
            Some((prev_gw, prev_metric, _, _)) => {
                (has_gateway && !*prev_gw) || (has_gateway == *prev_gw && metric < *prev_metric)
            }
        };
        if better {
            best = Some((has_gateway, metric, friendly, is_wifi));
        }
    }

    let Some((_, _, friendly, is_wifi)) = best else {
        return NetworkContext::default();
    };
    let wifi_ssid = if is_wifi {
        let friendly_owned = friendly.clone();
        cached_wifi_ssid(&friendly, move || {
            let mut cmd = std::process::Command::new("netsh");
            cmd.args(["wlan", "show", "interfaces"])
                .creation_flags(CREATE_NO_WINDOW);
            run_command_with_timeout(cmd, std::time::Duration::from_millis(1500))
                .filter(|out| out.status.success())
                .and_then(|out| {
                    parse_windows_netsh_ssid(
                        &String::from_utf8_lossy(&out.stdout),
                        Some(&friendly_owned),
                    )
                })
        })
    } else {
        None
    };

    NetworkContext {
        primary_service: sanitize_context_value(Some(friendly.clone())),
        primary_interface: sanitize_context_value(Some(friendly)),
        wifi_ssid: sanitize_ssid(wifi_ssid),
    }
}

#[cfg(target_os = "windows")]
fn wide_ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 && len < 512 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) const NETWORK_WATCH_TRAILING_DEBOUNCE: std::time::Duration =
    std::time::Duration::from_millis(400);
#[cfg(any(target_os = "macos", test))]
pub(crate) const NETWORK_WATCH_MAX_COALESCE_WINDOW: std::time::Duration =
    std::time::Duration::from_millis(1200);

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkChangeReason {
    DynamicStore,
    SystemWake,
}

/// Lock-free dirty flags shared between macOS main RunLoop callbacks and the daemon backend loop.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
pub struct NetworkWatchSignal {
    network_dirty: std::sync::atomic::AtomicBool,
    wake_dirty: std::sync::atomic::AtomicBool,
}

#[cfg(any(target_os = "macos", test))]
impl NetworkWatchSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_network_dirty(&self) {
        self.network_dirty
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn mark_wake_dirty(&self) {
        self.wake_dirty
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Atomically drain newly observed `(network_dirty, wake_dirty)` flags.
    pub fn take(&self) -> (bool, bool) {
        let network = self
            .network_dirty
            .swap(false, std::sync::atomic::Ordering::AcqRel);
        let wake = self
            .wake_dirty
            .swap(false, std::sync::atomic::Ordering::AcqRel);
        (network, wake)
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct PendingNetworkChange {
    reason: NetworkChangeReason,
    first_dirty_at: std::time::Instant,
    last_dirty_at: std::time::Instant,
}

/// Trailing-debounce (400ms) + max-cap (1200ms) coalescer driven by the daemon's 100ms tick.
/// Pending state is cleared only when consumed via `take_ready`, and `SystemWake` always
/// takes priority over `DynamicStore` within the same coalesce window.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
pub struct NetworkChangeCoalescer {
    pending: Option<PendingNetworkChange>,
}

#[cfg(any(target_os = "macos", test))]
impl NetworkChangeCoalescer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, now: std::time::Instant, network_dirty: bool, wake_dirty: bool) {
        if !network_dirty && !wake_dirty {
            return;
        }
        let incoming = if wake_dirty {
            NetworkChangeReason::SystemWake
        } else {
            NetworkChangeReason::DynamicStore
        };
        match &mut self.pending {
            Some(pending) => {
                pending.last_dirty_at = pending.last_dirty_at.max(now);
                if incoming == NetworkChangeReason::SystemWake {
                    pending.reason = NetworkChangeReason::SystemWake;
                }
            }
            None => {
                self.pending = Some(PendingNetworkChange {
                    reason: incoming,
                    first_dirty_at: now,
                    last_dirty_at: now,
                });
            }
        }
    }

    pub fn ingest(&mut self, now: std::time::Instant, signal: &NetworkWatchSignal) {
        let (network_dirty, wake_dirty) = signal.take();
        self.observe(now, network_dirty, wake_dirty);
    }

    pub fn is_ready(&self, now: std::time::Instant) -> bool {
        let Some(pending) = self.pending else {
            return false;
        };
        let trailing_deadline = pending.last_dirty_at + NETWORK_WATCH_TRAILING_DEBOUNCE;
        let cap_deadline = pending.first_dirty_at + NETWORK_WATCH_MAX_COALESCE_WINDOW;
        now >= trailing_deadline.min(cap_deadline)
    }

    pub fn take_ready(&mut self, now: std::time::Instant) -> Option<NetworkChangeReason> {
        if !self.is_ready(now) {
            return None;
        }
        self.pending.take().map(|pending| pending.reason)
    }
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn is_relevant_dynamic_store_key(key: &str) -> bool {
    if matches!(
        key,
        "State:/Network/Global/IPv4"
            | "State:/Network/Global/IPv6"
            | "State:/Network/Global/DNS"
            | "State:/Network/Interface"
    ) {
        return true;
    }
    let Some(rest) = key.strip_prefix("State:/Network/Interface/") else {
        return false;
    };
    let Some((iface, suffix)) = rest.split_once('/') else {
        return false;
    };
    if iface.is_empty() || !matches!(suffix, "AirPort" | "Link" | "IPv4" | "IPv6") {
        return false;
    }
    const IGNORED_PREFIXES: &[&str] = &["lo", "awdl", "llw", "anpi", "XHC", "gif", "stf"];
    !IGNORED_PREFIXES
        .iter()
        .any(|prefix| iface.starts_with(prefix))
}

/// Evaluate whether an `SCDynamicStore` callback's `changedKeys` should mark network state dirty.
///
/// Per Apple's `SCDynamicStore.h` contract, an empty `changedKeys` array signals that `configd`
/// restarted / reconnected and all monitored keys must be re-read.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn should_trigger_dynamic_store_change<I, S>(changed_keys: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut saw_any = false;
    for key in changed_keys {
        saw_any = true;
        if is_relevant_dynamic_store_key(key.as_ref()) {
            return true;
        }
    }
    !saw_any
}

#[cfg(target_os = "macos")]
struct DynamicStoreRegistration {
    run_loop: core_foundation::runloop::CFRunLoop,
    source: core_foundation::runloop::CFRunLoopSource,
    _store: system_configuration::dynamic_store::SCDynamicStore,
}

#[cfg(target_os = "macos")]
impl Drop for DynamicStoreRegistration {
    fn drop(&mut self) {
        // Remove from the exact mode used at registration before dropping source then store.
        // Never call CFRunLoopStop here because this shares the AppKit main RunLoop.
        let mode = unsafe { core_foundation::runloop::kCFRunLoopCommonModes };
        self.run_loop.remove_source(&self.source, mode);
    }
}

#[cfg(target_os = "macos")]
struct WakeObserver(
    objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>,
);

#[cfg(target_os = "macos")]
impl Drop for WakeObserver {
    fn drop(&mut self) {
        unsafe {
            objc2_app_kit::NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .removeObserver((*self.0).as_ref());
        }
    }
}

/// Main-RunLoop macOS watcher combining `SCDynamicStore` network notifications and
/// `NSWorkspaceDidWakeNotification` without spawning extra RunLoop threads.
#[cfg(target_os = "macos")]
pub struct MacNetworkWatcher {
    dynamic_store: Option<DynamicStoreRegistration>,
    _wake_observer: WakeObserver,
}

#[cfg(target_os = "macos")]
impl MacNetworkWatcher {
    pub fn register_on_main_runloop(
        signal: std::sync::Arc<NetworkWatchSignal>,
        _mtm: objc2::MainThreadMarker,
    ) -> Self {
        let dynamic_store = register_dynamic_store_on_main_runloop(std::sync::Arc::clone(&signal));
        if dynamic_store.is_none() {
            eprintln!(
                "[verge] [warning] macOS SCDynamicStore network watcher unavailable; falling back to 2s scene polling"
            );
        }
        let wake_observer = register_wake_observer(signal);
        Self {
            dynamic_store,
            _wake_observer: wake_observer,
        }
    }

    pub fn is_dynamic_store_active(&self) -> bool {
        self.dynamic_store.is_some()
    }
}

#[cfg(target_os = "macos")]
fn dynamic_store_callout(
    _store: system_configuration::dynamic_store::SCDynamicStore,
    changed_keys: core_foundation::array::CFArray<core_foundation::string::CFString>,
    signal: &mut std::sync::Arc<NetworkWatchSignal>,
) {
    if should_trigger_dynamic_store_change(changed_keys.iter().map(|key| key.to_string())) {
        signal.mark_network_dirty();
    }
}

#[cfg(target_os = "macos")]
fn register_dynamic_store_on_main_runloop(
    signal: std::sync::Arc<NetworkWatchSignal>,
) -> Option<DynamicStoreRegistration> {
    use core_foundation::{
        array::CFArray,
        runloop::{CFRunLoop, kCFRunLoopCommonModes},
        string::CFString,
    };
    use system_configuration::dynamic_store::{
        SCDynamicStoreBuilder, SCDynamicStoreCallBackContext,
    };

    const WATCHED_KEYS: &[&str] = &[
        "State:/Network/Global/IPv4",
        "State:/Network/Global/IPv6",
        "State:/Network/Global/DNS",
        "State:/Network/Interface",
    ];
    const WATCHED_PATTERNS: &[&str] = &[
        "State:/Network/Interface/.*/AirPort",
        "State:/Network/Interface/.*/Link",
        "State:/Network/Interface/.*/IPv4",
        "State:/Network/Interface/.*/IPv6",
    ];

    let context = SCDynamicStoreCallBackContext {
        callout: dynamic_store_callout,
        info: signal,
    };
    let store = SCDynamicStoreBuilder::new("Verge network watcher")
        .callback_context(context)
        .build()?;

    let keys: Vec<CFString> = WATCHED_KEYS.iter().copied().map(CFString::new).collect();
    let patterns: Vec<CFString> = WATCHED_PATTERNS
        .iter()
        .copied()
        .map(CFString::new)
        .collect();
    let cf_keys = CFArray::from_CFTypes(&keys);
    let cf_patterns = CFArray::from_CFTypes(&patterns);
    if !store.set_notification_keys(&cf_keys, &cf_patterns) {
        return None;
    }

    let source = store.create_run_loop_source()?;
    let run_loop = CFRunLoop::get_main();
    let mode = unsafe { kCFRunLoopCommonModes };
    run_loop.add_source(&source, mode);

    Some(DynamicStoreRegistration {
        run_loop,
        source,
        _store: store,
    })
}

#[cfg(target_os = "macos")]
fn register_wake_observer(signal: std::sync::Arc<NetworkWatchSignal>) -> WakeObserver {
    use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
    use objc2_foundation::{NSNotification, NSOperationQueue};

    let workspace = NSWorkspace::sharedWorkspace();
    let block = block2::RcBlock::new(move |_notification: std::ptr::NonNull<NSNotification>| {
        signal.mark_wake_dirty();
    });
    let main_queue = NSOperationQueue::mainQueue();
    let observer = unsafe {
        workspace
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceDidWakeNotification),
                None,
                Some(&main_queue),
                &block,
            )
    };
    WakeObserver(observer)
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_linux_default_route_and_windows_netsh_ssid() {
        let proc_route = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
lo\t00000000\t00000000\t0001\t0\t0\t0\t00000000\n\
utun0\t00000000\t00000000\t0001\t0\t0\t10\t00000080\n\
eth0\t00000000\t0102A8C0\t0003\t0\t0\t100\t00000000\n\
wlan0\t00000000\t0102A8C0\t0003\t0\t0\t600\t00000000\n";
        assert_eq!(
            parse_linux_proc_net_route_default_iface(proc_route),
            Some("eth0".into())
        );
        let netsh = "    Name                   : Wi-Fi 2\r\n    SSID                   : OtherNet\r\n    Name                   : Wi-Fi\r\n    SSID                   : Office-5G \r\n    BSSID                  : aa:bb:cc:dd:ee:ff\r\n";
        assert_eq!(
            parse_windows_netsh_ssid(netsh, Some("Wi-Fi")),
            Some("Office-5G ".into())
        );
    }

    use super::*;

    #[test]
    fn sanitize_context_filters_redacted_empty_and_control_values() {
        assert_eq!(sanitize_context_value(None), None);
        assert_eq!(sanitize_context_value(Some("   ".into())), None);
        assert_eq!(sanitize_context_value(Some("<redacted>".into())), None);
        assert_eq!(sanitize_context_value(Some("<REDACTED>".into())), None);
        assert_eq!(
            sanitize_context_value(Some("Wi-Fi\n".into())),
            Some("Wi-Fi".into())
        );
        assert_eq!(sanitize_context_value(Some("bad\x00ssid".into())), None);
        assert_eq!(
            sanitize_context_value(Some("  Office-5G  ".into())),
            Some("Office-5G".into())
        );
        assert_eq!(sanitize_ssid(Some("<redacted>".into())), None);
        assert_eq!(
            sanitize_ssid(Some("Office ".into())),
            Some("Office ".into())
        );
    }

    #[test]
    fn dynamic_store_key_filter_and_empty_changed_keys_handling() {
        // Empty changedKeys indicates configd restarted and must always trigger a refresh.
        assert!(should_trigger_dynamic_store_change(
            std::iter::empty::<&str>()
        ));

        // Watched global and interface keys trigger refresh.
        for key in [
            "State:/Network/Global/IPv4",
            "State:/Network/Global/IPv6",
            "State:/Network/Global/DNS",
            "State:/Network/Interface",
            "State:/Network/Interface/en0/AirPort",
            "State:/Network/Interface/en0/Link",
            "State:/Network/Interface/en0/IPv4",
            "State:/Network/Interface/utun4/IPv4",
            "State:/Network/Interface/utun4/IPv6",
            "State:/Network/Interface/ipsec0/Link",
        ] {
            assert!(
                is_relevant_dynamic_store_key(key),
                "expected relevant: {key}"
            );
            assert!(should_trigger_dynamic_store_change([key]));
        }

        // Noisy Apple internal interfaces and unrelated keys are ignored when non-empty.
        let ignored = [
            "State:/Network/Interface/lo0/IPv4",
            "State:/Network/Interface/awdl0/Link",
            "State:/Network/Interface/llw0/IPv6",
            "State:/Network/Interface/anpi0/Link",
            "State:/Network/Interface/XHC0/IPv4",
            "State:/Network/Interface/gif0/IPv4",
            "State:/Network/Interface/stf0/IPv6",
            "State:/Network/Interface/en0/DHCP",
            "Setup:/Network/Global/IPv4",
        ];
        for key in ignored {
            assert!(
                !is_relevant_dynamic_store_key(key),
                "expected ignored: {key}"
            );
        }
        assert!(!should_trigger_dynamic_store_change(ignored));
        assert!(should_trigger_dynamic_store_change([
            "State:/Network/Interface/awdl0/Link",
            "State:/Network/Interface/utun4/IPv4",
        ]));
    }

    #[test]
    fn coalescer_respects_trailing_debounce_and_max_cap_window() {
        use std::time::{Duration, Instant};

        let t0 = Instant::now();
        let mut coalescer = NetworkChangeCoalescer::new();
        assert!(!coalescer.is_ready(t0));
        assert_eq!(coalescer.take_ready(t0), None);

        // Single change fires after 400ms trailing debounce.
        coalescer.observe(t0, true, false);
        assert!(!coalescer.is_ready(t0 + Duration::from_millis(399)));
        assert_eq!(coalescer.take_ready(t0 + Duration::from_millis(399)), None);
        assert!(coalescer.is_ready(t0 + Duration::from_millis(400)));
        // is_ready does not consume pending state until take_ready is called.
        assert!(coalescer.is_ready(t0 + Duration::from_millis(400)));
        assert_eq!(
            coalescer.take_ready(t0 + Duration::from_millis(400)),
            Some(NetworkChangeReason::DynamicStore)
        );
        assert_eq!(coalescer.take_ready(t0 + Duration::from_millis(500)), None);

        // Continuous burst every 200ms is capped at 1200ms from first dirty event.
        for step in [0_u64, 200, 400, 600, 800, 1000] {
            coalescer.observe(t0 + Duration::from_millis(step), true, false);
            assert!(
                !coalescer.is_ready(t0 + Duration::from_millis(step + 150)),
                "unexpected early trigger at step {step}"
            );
        }
        assert!(!coalescer.is_ready(t0 + Duration::from_millis(1199)));
        assert_eq!(
            coalescer.take_ready(t0 + Duration::from_millis(1200)),
            Some(NetworkChangeReason::DynamicStore)
        );
    }

    #[test]
    fn coalescer_prioritizes_system_wake_over_dynamic_store() {
        use std::time::{Duration, Instant};

        let t0 = Instant::now();
        let signal = NetworkWatchSignal::new();
        let mut coalescer = NetworkChangeCoalescer::new();

        // DynamicStore followed by SystemWake upgrades to SystemWake.
        signal.mark_network_dirty();
        coalescer.ingest(t0, &signal);
        assert_eq!(signal.take(), (false, false));
        signal.mark_wake_dirty();
        coalescer.ingest(t0 + Duration::from_millis(100), &signal);
        assert_eq!(
            coalescer.take_ready(t0 + Duration::from_millis(500)),
            Some(NetworkChangeReason::SystemWake)
        );

        // SystemWake followed by DynamicStore retains SystemWake priority.
        signal.mark_wake_dirty();
        coalescer.ingest(t0 + Duration::from_millis(600), &signal);
        signal.mark_network_dirty();
        coalescer.ingest(t0 + Duration::from_millis(750), &signal);
        assert_eq!(
            coalescer.take_ready(t0 + Duration::from_millis(1150)),
            Some(NetworkChangeReason::SystemWake)
        );
    }
}
