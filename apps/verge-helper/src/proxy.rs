//! Atomic macOS SystemConfiguration proxy writer for the root helper.
//! Applies all requested services in a single SCPreferences lock/commit/apply transaction.
use std::time::{Duration, Instant};

use super::{HelperFailure, validate_pac_url};
use core_foundation::{
    array::CFArray,
    base::{CFRelease, CFType, TCFType},
    dictionary::{CFDictionary, CFMutableDictionary},
    number::CFNumber,
    string::CFString,
};
use system_configuration_sys::{
    network_configuration::{
        SCNetworkProtocolGetConfiguration, SCNetworkProtocolSetConfiguration,
        SCNetworkServiceCopyAll, SCNetworkServiceCopyProtocol, SCNetworkServiceGetName,
        SCNetworkServiceRef,
    },
    preferences::{
        SCPreferencesApplyChanges, SCPreferencesCommitChanges, SCPreferencesCreate,
        SCPreferencesLock, SCPreferencesRef, SCPreferencesUnlock,
    },
};
use verge_helper_protocol::{SystemProxyProtocolPatch, SystemProxyServicePatch};

struct PrefsGuard(SCPreferencesRef);

impl Drop for PrefsGuard {
    fn drop(&mut self) {
        // SAFETY: self.0 is a valid owned +1 SCPreferencesRef from SCPreferencesCreate.
        unsafe { CFRelease(self.0.cast()) };
    }
}

struct LockGuard(SCPreferencesRef);

impl Drop for LockGuard {
    fn drop(&mut self) {
        // SAFETY: self.0 is held locked for the lifetime of this guard.
        unsafe {
            SCPreferencesUnlock(self.0);
        }
    }
}

const SC_PREFERENCES_LOCK_POLL: Duration = Duration::from_millis(25);

pub(super) fn apply(
    services: &[SystemProxyServicePatch],
    deadline: Instant,
) -> Result<(), HelperFailure> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(HelperFailure::new(
            "system_proxy_unsupported",
            "System proxy atomic apply requires root privileges",
        ));
    }
    for patch in services {
        if let Some(url) = &patch.auto_proxy_url {
            validate_pac_url(url)
                .map_err(|message| HelperFailure::new("invalid_proxy_config", message))?;
        }
    }
    let session_name = CFString::new("Verge helper system proxy");
    // SAFETY: session_name stays alive for the call; null allocator/prefsID use defaults.
    let raw_prefs = unsafe {
        SCPreferencesCreate(
            std::ptr::null(),
            session_name.as_concrete_TypeRef(),
            std::ptr::null(),
        )
    };
    if raw_prefs.is_null() {
        return Err(HelperFailure::new(
            "system_proxy_failed",
            "Could not open network preferences",
        ));
    }
    let prefs = PrefsGuard(raw_prefs);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(HelperFailure::new(
                "request_timeout",
                "Timed out waiting to lock network preferences",
            ));
        }
        // SAFETY: wait=0 attempts non-blocking exclusive acquisition so a stuck peer
        // cannot hold the helper's global backend mutex indefinitely.
        if unsafe { SCPreferencesLock(prefs.0, 0) } != 0 {
            break;
        }
        std::thread::sleep(SC_PREFERENCES_LOCK_POLL.min(remaining));
    }
    let _lock = LockGuard(prefs.0);
    // SAFETY: SCNetworkServiceCopyAll returns a +1 CFArray of SCNetworkServiceRef.
    let raw_services = unsafe { SCNetworkServiceCopyAll(prefs.0) };
    if raw_services.is_null() {
        return Err(HelperFailure::new(
            "system_proxy_failed",
            "Could not list network services",
        ));
    }
    let all_services: CFArray<*const std::ffi::c_void> =
        unsafe { CFArray::wrap_under_create_rule(raw_services) };
    let protocol_type = CFString::new("Proxies");
    for patch in services {
        let wanted = CFString::new(&patch.service);
        let mut matched: Option<SCNetworkServiceRef> = None;
        for raw_service in all_services.iter() {
            let service = (*raw_service) as SCNetworkServiceRef;
            let raw_name = unsafe { SCNetworkServiceGetName(service) };
            if raw_name.is_null() {
                continue;
            }
            let name = unsafe { CFString::wrap_under_get_rule(raw_name) };
            if name != wanted {
                continue;
            }
            if matched.is_some() {
                return Err(HelperFailure::new(
                    "system_proxy_failed",
                    format!("ambiguous network service name '{}'", patch.service),
                ));
            }
            matched = Some(service);
        }
        let service = matched.ok_or_else(|| {
            HelperFailure::new(
                "system_proxy_failed",
                format!("managed network service '{}' not found", patch.service),
            )
        })?;
        let raw_protocol =
            unsafe { SCNetworkServiceCopyProtocol(service, protocol_type.as_concrete_TypeRef()) };
        if raw_protocol.is_null() {
            return Err(HelperFailure::new(
                "system_proxy_failed",
                format!("network service '{}' has no proxy protocol", patch.service),
            ));
        }
        let _protocol = unsafe { CFType::wrap_under_create_rule(raw_protocol.cast()) };
        let raw_dict = unsafe { SCNetworkProtocolGetConfiguration(raw_protocol) };
        let mut dict = if raw_dict.is_null() {
            CFMutableDictionary::<CFString, CFType>::new()
        } else {
            let existing =
                unsafe { CFDictionary::<CFString, CFType>::wrap_under_get_rule(raw_dict) };
            CFMutableDictionary::from(&existing)
        };
        update_protocol(&mut dict, "HTTP", &patch.web);
        update_protocol(&mut dict, "HTTPS", &patch.secure_web);
        update_protocol(&mut dict, "SOCKS", &patch.socks);
        dict.set(
            CFString::new("ProxyAutoConfigEnable"),
            CFNumber::from(i32::from(patch.auto_proxy_enabled)).as_CFType(),
        );
        match &patch.auto_proxy_url {
            Some(url) => dict.set(
                CFString::new("ProxyAutoConfigURLString"),
                CFString::new(url).as_CFType(),
            ),
            None => dict.remove(CFString::new("ProxyAutoConfigURLString")),
        }
        if patch.bypass.is_empty() {
            dict.remove(CFString::new("ExceptionsList"));
        } else {
            let entries: Vec<CFString> = patch.bypass.iter().map(|s| CFString::new(s)).collect();
            dict.set(
                CFString::new("ExceptionsList"),
                CFArray::from_CFTypes(&entries).as_CFType(),
            );
        }
        if unsafe { SCNetworkProtocolSetConfiguration(raw_protocol, dict.as_concrete_TypeRef()) }
            == 0
        {
            return Err(HelperFailure::new(
                "system_proxy_failed",
                format!(
                    "failed to stage proxy configuration for '{}'",
                    patch.service
                ),
            ));
        }
    }
    // Do not start a late commit after a contended lock consumed the budget.
    if Instant::now() >= deadline {
        return Err(HelperFailure::new(
            "request_timeout",
            "System proxy deadline expired before commit",
        ));
    }
    if unsafe { SCPreferencesCommitChanges(prefs.0) } == 0 {
        return Err(HelperFailure::new(
            "system_proxy_failed",
            "failed to commit network preferences",
        ));
    }
    if unsafe { SCPreferencesApplyChanges(prefs.0) } == 0 {
        return Err(HelperFailure::new(
            "system_proxy_failed",
            "failed to apply network preferences",
        ));
    }
    Ok(())
}

fn update_protocol(
    dict: &mut CFMutableDictionary<CFString, CFType>,
    prefix: &str,
    patch: &SystemProxyProtocolPatch,
) {
    dict.set(
        CFString::new(&format!("{prefix}Enable")),
        CFNumber::from(i32::from(patch.enabled)).as_CFType(),
    );
    if patch.enabled || !patch.host.is_empty() || patch.port != 0 {
        dict.set(
            CFString::new(&format!("{prefix}Proxy")),
            CFString::new(&patch.host).as_CFType(),
        );
        dict.set(
            CFString::new(&format!("{prefix}Port")),
            CFNumber::from(i32::from(patch.port)).as_CFType(),
        );
    }
}
