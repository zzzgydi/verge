//! Fresh, read-only preference snapshots. Writes still use the checked sysproxy backend.
use super::*;
use core_foundation::{
    array::CFArray,
    base::{CFType, TCFType},
    dictionary::CFDictionary,
    number::CFNumber,
    string::CFString,
};
use system_configuration::{
    dynamic_store::SCDynamicStoreBuilder,
    network_configuration::SCNetworkService,
    preferences::SCPreferences,
    sys::network_configuration::{
        SCNetworkProtocolGetConfiguration, SCNetworkServiceCopyProtocol,
        SCNetworkServiceGetEnabled, SCNetworkServiceGetName, SCNetworkServiceGetServiceID,
    },
};

pub(super) fn active_services() -> Result<Vec<String>, AppError> {
    let name = CFString::new("Verge active network services");
    let raw = unsafe {
        system_configuration::sys::preferences::SCPreferencesCreate(
            std::ptr::null(),
            name.as_concrete_TypeRef(),
            std::ptr::null(),
        )
    };
    if raw.is_null() {
        return Err(platform_error("could not open network preferences"));
    }
    let prefs = unsafe { SCPreferences::wrap_under_create_rule(raw) };
    let all = SCNetworkService::get_services(&prefs);
    let mut enabled_services: Vec<(String, String)> = Vec::new();
    for service in all.iter() {
        if unsafe { SCNetworkServiceGetEnabled(service.as_concrete_TypeRef()) } == 0 {
            continue;
        }
        let raw_name = unsafe { SCNetworkServiceGetName(service.as_concrete_TypeRef()) };
        if raw_name.is_null() {
            continue;
        }
        let service_name = unsafe { CFString::wrap_under_get_rule(raw_name) }.to_string();
        if service_name.trim().is_empty() {
            continue;
        }
        let raw_id = unsafe { SCNetworkServiceGetServiceID(service.as_concrete_TypeRef()) };
        let service_id = if raw_id.is_null() {
            String::new()
        } else {
            unsafe { CFString::wrap_under_get_rule(raw_id) }.to_string()
        };
        enabled_services.push((service_id, service_name));
    }
    if enabled_services.is_empty() {
        return Err(platform_error("no enabled network services found"));
    }
    let Some(store) = SCDynamicStoreBuilder::new("Verge active network services").build() else {
        return Ok(enabled_services.into_iter().map(|(_, name)| name).collect());
    };
    let mut primary_ids: Vec<String> = Vec::new();
    for global_key in ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6"] {
        if let Some(raw_dict) = store
            .get(global_key)
            .and_then(|v| v.downcast_into::<CFDictionary>())
        {
            let dict = unsafe {
                CFDictionary::<CFString, CFType>::wrap_under_get_rule(raw_dict.as_concrete_TypeRef())
            };
            if let Some(id) = dict
                .find(CFString::new("PrimaryService"))
                .and_then(|v| v.downcast::<CFString>())
                .map(|s| s.to_string())
                && !primary_ids.contains(&id)
            {
                primary_ids.push(id);
            }
        }
    }
    let mut active = Vec::new();
    for id in &primary_ids {
        if let Some((_, service_name)) = enabled_services.iter().find(|(sid, _)| sid == id)
            && !active.contains(service_name)
        {
            active.push(service_name.clone());
        }
    }
    for (sid, service_name) in &enabled_services {
        if sid.is_empty() || active.contains(service_name) {
            continue;
        }
        let has_addr = ["IPv4", "IPv6"].iter().any(|family| {
            store
                .get(format!("State:/Network/Service/{sid}/{family}").as_str())
                .and_then(|v| v.downcast_into::<CFDictionary>())
                .map(|raw_dict| unsafe {
                    CFDictionary::<CFString, CFType>::wrap_under_get_rule(
                        raw_dict.as_concrete_TypeRef(),
                    )
                })
                .and_then(|dict| dict.find(CFString::new("Addresses")).map(|v| v.clone()))
                .and_then(|v| v.downcast::<CFArray>())
                .is_some_and(|arr| !arr.is_empty())
        });
        if has_addr {
            active.push(service_name.clone());
        }
    }
    if !active.is_empty() {
        Ok(active)
    } else {
        Ok(enabled_services.into_iter().map(|(_, name)| name).collect())
    }
}

pub(super) fn read(services: &[String]) -> Result<Vec<SystemProxyServiceState>, AppError> {
    // A new session for every read sees committed changes, including external writers.
    let name = CFString::new("Verge proxy snapshot");
    let raw = unsafe {
        system_configuration::sys::preferences::SCPreferencesCreate(
            std::ptr::null(),
            name.as_concrete_TypeRef(),
            std::ptr::null(),
        )
    };
    if raw.is_null() {
        return Err(platform_error("could not open network preferences"));
    }
    let prefs = unsafe { SCPreferences::wrap_under_create_rule(raw) };
    let all = SCNetworkService::get_services(&prefs);
    services
        .iter()
        .map(|name| {
            let wanted = CFString::new(name);
            let mut found = None;
            for service in all.iter() {
                // These Get values are borrowed from the retained service/session.
                let raw_name = unsafe { SCNetworkServiceGetName(service.as_concrete_TypeRef()) };
                if raw_name.is_null()
                    || unsafe { CFString::wrap_under_get_rule(raw_name) } != wanted
                {
                    continue;
                }
                if found.is_some() {
                    return Err(platform_error("ambiguous network service name"));
                }
                let raw = unsafe {
                    SCNetworkServiceCopyProtocol(
                        service.as_concrete_TypeRef(),
                        CFString::new("Proxies").as_concrete_TypeRef(),
                    )
                };
                if raw.is_null() {
                    return Err(platform_error("network service has no proxy protocol"));
                }
                // Copy owns the protocol; keep it alive until its borrowed dictionary is retained.
                let _protocol = unsafe { CFType::wrap_under_create_rule(raw.cast()) };
                let dict = unsafe { SCNetworkProtocolGetConfiguration(raw) };
                if dict.is_null() {
                    return Err(platform_error("network service has no proxy configuration"));
                }
                let dict = unsafe { CFDictionary::<CFString, CFType>::wrap_under_get_rule(dict) };
                found = Some(parse(name, &dict)?);
            }
            found.ok_or_else(|| platform_error("managed network service not found"))
        })
        .collect()
}

fn string(dict: &CFDictionary<CFString, CFType>, key: &str) -> Result<String, AppError> {
    dict.find(CFString::new(key))
        .map(|v| {
            v.downcast::<CFString>()
                .map(|s| s.to_string())
                .ok_or_else(|| platform_error("invalid proxy string"))
        })
        .unwrap_or_else(|| Ok(String::new()))
}

fn number(dict: &CFDictionary<CFString, CFType>, key: &str) -> Result<i64, AppError> {
    dict.find(CFString::new(key))
        .map(|v| {
            v.downcast::<CFNumber>()
                .and_then(|v| v.to_i64())
                .ok_or_else(|| platform_error("invalid proxy number"))
        })
        .unwrap_or(Ok(0))
}

fn enabled(dict: &CFDictionary<CFString, CFType>, key: &str) -> Result<bool, AppError> {
    match number(dict, key)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(platform_error("invalid proxy switch")),
    }
}

fn parse(
    name: &str,
    dict: &CFDictionary<CFString, CFType>,
) -> Result<SystemProxyServiceState, AppError> {
    let protocol = |prefix: &str| -> Result<ProxyProtocolState, AppError> {
        let enabled = enabled(dict, &format!("{prefix}Enable"))?;
        let host = string(dict, &format!("{prefix}Proxy"))?.trim().to_owned();
        let port =
            u16::try_from(number(dict, &format!("{prefix}Port"))?).map_err(platform_error)?;
        if enabled || !host.is_empty() || port != 0 {
            ProxyEndpoint::new(&host, port)?;
        }
        Ok(ProxyProtocolState {
            enabled,
            endpoint: ProxyEndpoint { host, port },
        })
    };
    let url = string(dict, "ProxyAutoConfigURLString")?;
    let url = url.trim();
    let url = url
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(url)
        .to_owned();
    let url = (!url.is_empty() && url != "(null)").then_some(url);
    let enabled = enabled(dict, "ProxyAutoConfigEnable")?;
    if enabled && url.is_none() {
        return Err(platform_error("enabled PAC has no URL"));
    }
    if let Some(url) = &url {
        validate_argument("PAC URL", url)?;
    }
    let mut bypass = Vec::new();
    if let Some(value) = dict.find(CFString::new("ExceptionsList")) {
        let values = value
            .downcast::<CFArray>()
            .ok_or_else(|| platform_error("invalid bypass list"))?;
        for value in values.iter() {
            let value = unsafe { CFType::wrap_under_get_rule(*value) };
            let domain = value
                .downcast::<CFString>()
                .ok_or_else(|| platform_error("invalid bypass entry"))?
                .to_string();
            let domain = domain.trim();
            if domain.is_empty() {
                continue;
            }
            if domain.chars().any(|c| c.is_control() || c.is_whitespace())
                || domain.contains(',')
                || domain.starts_with('-')
                || domain.eq_ignore_ascii_case("Empty")
            {
                return Err(platform_error("invalid bypass entry"));
            }
            bypass.push(domain.to_owned());
        }
    }
    Ok(SystemProxyServiceState {
        service: name.into(),
        web: protocol("HTTP")?,
        secure_web: protocol("HTTPS")?,
        socks: protocol("SOCKS")?,
        auto_proxy: AutoProxyState { enabled, url },
        bypass,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "reads local network preferences without writing them"]
    fn native_snapshot_matches_readonly_networksetup() {
        let mut legacy =
            MacSystemProxy::new(SystemProxyRunner, "/nonexistent/verge-proxy-review.json");
        let services = legacy.list_network_services().unwrap();
        for round in 0..3 {
            let before = legacy.state(&services).unwrap().services;
            let started = std::time::Instant::now();
            let native = read(&services).unwrap();
            let elapsed = started.elapsed();
            let after = legacy.state(&services).unwrap().services;
            assert!(before == after, "system changed during read comparison");
            assert!(
                native == after,
                "native/CLI mismatch (values intentionally omitted)"
            );
            println!(
                "round={round} services={} native_us={}",
                services.len(),
                elapsed.as_micros()
            );
        }
    }
    #[test]
    #[ignore = "reads local network preferences without writing them"]
    fn active_services_returns_active_subset_fast() {
        for round in 0..3 {
            let started = std::time::Instant::now();
            let active = active_services().unwrap();
            let elapsed = started.elapsed();
            assert!(!active.is_empty());
            println!(
                "round={round} active_services={active:?} elapsed_us={}",
                elapsed.as_micros()
            );
        }
    }

    #[test]
    fn empty_disabled_fields_and_configured_endpoints_match_cli_semantics() {
        let dict = CFDictionary::from_CFType_pairs(&[]);
        let state = parse("test", &dict).unwrap();
        assert!(!state.web.enabled);
        assert_eq!(state.web.endpoint.port, 0);
        let dict = CFDictionary::from_CFType_pairs(&[
            (CFString::new("HTTPEnable"), CFNumber::from(1).as_CFType()),
            (
                CFString::new("HTTPProxy"),
                CFString::new("127.0.0.1").as_CFType(),
            ),
            (CFString::new("HTTPPort"), CFNumber::from(7897).as_CFType()),
            (
                CFString::new("ProxyAutoConfigURLString"),
                CFString::new("\"\"").as_CFType(),
            ),
        ]);
        let state = parse("test", &dict).unwrap();
        assert!(state.web.enabled);
        assert_eq!(state.web.endpoint.port, 7897);
        assert_eq!(state.auto_proxy.url, None);
    }
    #[test]
    fn malformed_native_values_are_rejected_for_cli_fallback() {
        for value in [
            CFNumber::from(65536).as_CFType(),
            CFString::new("7897").as_CFType(),
        ] {
            let dict = CFDictionary::from_CFType_pairs(&[(CFString::new("HTTPPort"), value)]);
            assert!(parse("test", &dict).is_err());
        }
    }
}
