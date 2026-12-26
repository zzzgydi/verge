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


#[cfg(any(target_os = "linux", target_os = "windows"))]
fn run_command_with_timeout(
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
        let cached = if same_iface {
            guard.ssid.clone()
        } else {
            None
        };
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
            current_adapter_matches = expected_adapter
                .is_none_or(|expected| name.eq_ignore_ascii_case(expected));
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
        if adapter.OperStatus != IF_OPER_STATUS_UP
            || adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK
        {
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
}
