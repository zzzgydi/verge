use crate::domain::{AppError, ErrorCode, TAILSCALE_PROXY, TailscaleSettings};
use serde_yaml::{Mapping, Value};

pub(super) fn inject(root: &mut Mapping, settings: &TailscaleSettings) -> Result<(), AppError> {
    for key in ["proxies", "proxy-groups"] {
        if let Some(items) = root.get_mut(key).and_then(Value::as_sequence_mut) {
            for item in items {
                if item.get("name").and_then(Value::as_str) == Some(TAILSCALE_PROXY) {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Proxy name Verge-Tailscale is already in use",
                    ));
                }
                // Subscription groups using include-all must not select the private route.
                if key == "proxy-groups"
                    && ["include-all", "include-all-proxies"]
                        .iter()
                        .any(|k| item.get(*k).and_then(Value::as_bool) == Some(true))
                {
                    let exclude = format!("^{TAILSCALE_PROXY}$");
                    let filter = match item.get("exclude-filter").and_then(Value::as_str) {
                        Some(old) if !old.is_empty() => format!("{old}`{exclude}"),
                        _ => exclude,
                    };
                    item["exclude-filter"] = Value::String(filter);
                }
            }
        }
    }
    let mut proxy = serde_yaml::to_value(serde_json::json!({
        "name": TAILSCALE_PROXY,
        "type": "tailscale",
        "hostname": settings.hostname,
        "state-dir": "./verge-tailscale",
        "udp": true,
        "accept-routes": !settings.subnets.is_empty()
    }))
    .map_err(super::storage_error)?;
    if let Some(ip) = settings.exit_node {
        proxy["exit-node"] = Value::String(ip.to_string());
    }
    sequence(root, "proxies")?.push(proxy);
    let mut routes = Vec::new();
    if settings.magic_dns {
        routes.push(Value::String(format!(
            "DOMAIN-SUFFIX,ts.net,{TAILSCALE_PROXY}"
        )));
        if let Some(dns) = root.get_mut("dns").and_then(Value::as_mapping_mut)
            && dns.get("enable").and_then(Value::as_bool) == Some(true)
        {
            let policy = dns
                .entry(Value::String("nameserver-policy".into()))
                .or_insert(Value::Null);
            if policy.is_null() {
                *policy = Value::Mapping(Mapping::new());
            }
            let policy = policy.as_mapping_mut().ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    "dns.nameserver-policy must be a mapping",
                )
            })?;
            policy.insert(
                Value::String("+.ts.net".into()),
                Value::String(format!("tailscale://{TAILSCALE_PROXY}")),
            );
        }
    }
    if settings.route_ips {
        routes.push(Value::String(format!(
            "IP-CIDR,100.64.0.0/10,{TAILSCALE_PROXY},no-resolve"
        )));
        routes.push(Value::String(format!(
            "IP-CIDR6,fd7a:115c:a1e0::/48,{TAILSCALE_PROXY},no-resolve"
        )));
    }
    for subnet in &settings.subnets {
        let kind = if subnet.addr().is_ipv4() {
            "IP-CIDR"
        } else {
            "IP-CIDR6"
        };
        routes.push(Value::String(format!(
            "{kind},{subnet},{TAILSCALE_PROXY},no-resolve"
        )));
    }
    if !routes.is_empty() {
        sequence(root, "rules")?.splice(..0, routes);
    }
    Ok(())
}

fn sequence<'a>(root: &'a mut Mapping, key: &str) -> Result<&'a mut Vec<Value>, AppError> {
    let value = root
        .entry(Value::String(key.to_string()))
        .or_insert(Value::Null);
    if value.is_null() {
        *value = Value::Sequence(vec![]);
    }
    value
        .as_sequence_mut()
        .ok_or_else(|| AppError::new(ErrorCode::ValidationFailed, format!("{key} must be a list")))
}
