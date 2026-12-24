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
        #[cfg(not(target_os = "macos"))]
        {
            NetworkContext::default()
        }
    }
}

#[cfg(any(target_os = "macos", test))]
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
#[cfg(any(target_os = "macos", test))]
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

#[cfg(test)]
mod tests {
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
