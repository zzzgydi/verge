use crate::{
    domain::{AppError, ErrorCode},
    tap::{
        TAP_PROXY_NAME, TAP_RETURN_LISTENER_NAME, TapRuntimeInjection, TapScopeMode,
        TapUpstreamMode,
    },
};
use serde_yaml::{Mapping, Value};

pub(crate) fn loop_guard_clause(upstream_mode: TapUpstreamMode) -> String {
    match upstream_mode {
        TapUpstreamMode::MihomoLoopback => {
            wrap_not(&format!("(IN-NAME,{TAP_RETURN_LISTENER_NAME})"))
        }
        TapUpstreamMode::Direct => format!("IN-NAME,{TAP_RETURN_LISTENER_NAME},DIRECT"),
    }
}

pub(super) fn inject(root: &mut Mapping, injection: &TapRuntimeInjection) -> Result<(), AppError> {
    injection.config.validate()?;
    if injection.tap_proxy_port == 0 || injection.return_port == 0 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "tap proxy and return ports must be non-zero",
        ));
    }
    if injection.tap_proxy_port == injection.return_port {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "tap proxy port and return listener port must be distinct",
        ));
    }

    let config = injection.config.normalized();
    if injection.diagnostic_intersection
        && (config.scope_mode != TapScopeMode::Targeted
            || (config.domains.is_empty() && config.processes.is_empty()))
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Temporary capture requires a non-empty targeted scope",
        ));
    }

    prepare_proxy_injection(root, TAP_PROXY_NAME)?;

    if let Some(listeners) = root.get("listeners").and_then(Value::as_sequence) {
        for listener in listeners {
            if listener.get("name").and_then(Value::as_str) == Some(TAP_RETURN_LISTENER_NAME) {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!("Listener name {TAP_RETURN_LISTENER_NAME} is already in use"),
                ));
            }
        }
    }

    let listener = serde_yaml::to_value(serde_json::json!({
        "name": TAP_RETURN_LISTENER_NAME,
        "type": "http",
        "listen": "127.0.0.1",
        "port": injection.return_port,
    }))
    .map_err(super::storage_error)?;
    sequence(root, "listeners")?.push(listener);

    let proxy = serde_yaml::to_value(serde_json::json!({
        "name": TAP_PROXY_NAME,
        "type": "http",
        "server": "127.0.0.1",
        "port": injection.tap_proxy_port,
    }))
    .map_err(super::storage_error)?;
    sequence(root, "proxies")?.push(proxy);

    let not_return = wrap_not(&format!("(IN-NAME,{TAP_RETURN_LISTENER_NAME})"));
    let not_loopback = format!(
        "{},{}",
        wrap_not("(IP-CIDR,127.0.0.0/8,no-resolve)"),
        wrap_not("(IP-CIDR6,::1/128,no-resolve)")
    );

    // Mihomo's `type: http` outbound always dials TCP via `CONNECT host:port`.
    // `verge-tapd` rejects `CONNECT tap.local` with HTTP 405 (it only serves `http://tap.local/`
    // to clients pointed directly at its proxy port), so we do not inject a `tap.local` CONNECT
    // rule; CA install/export is handled directly in Verge's Cert & Scope tab.
    let mut rules = Vec::new();

    if config.upstream_mode == TapUpstreamMode::Direct {
        rules.push(Value::String(format!(
            "IN-NAME,{TAP_RETURN_LISTENER_NAME},DIRECT"
        )));
    }

    if injection.diagnostic_intersection {
        let domain_clauses: Vec<String> = config
            .domains
            .iter()
            .map(|domain| domain_clause(domain))
            .collect();
        let process_clauses: Vec<String> = config
            .processes
            .iter()
            .map(|process| process_clause(process))
            .collect();

        let mut target_clauses = Vec::with_capacity(3);
        if let Some(domains_clause) = build_any_clause(&domain_clauses) {
            target_clauses.push(domains_clause);
        }
        if let Some(processes_clause) = build_any_clause(&process_clauses) {
            target_clauses.push(processes_clause);
        }
        if let Some(bypass) = build_bypass_not(&config.bypass_hosts) {
            target_clauses.push(bypass);
        }

        let targets = target_clauses.join(",");
        if config.block_quic {
            rules.push(Value::String(format!(
                "AND,({not_return},(NETWORK,udp),(DST-PORT,443),{not_loopback},{targets}),REJECT"
            )));
        }
        rules.push(Value::String(format!(
            "AND,({not_return},(NETWORK,tcp),{not_loopback},{targets}),{TAP_PROXY_NAME}"
        )));
    } else {
        match config.scope_mode {
            TapScopeMode::Targeted => {
                if config.block_quic {
                    for domain in &config.domains {
                        let clause = domain_clause(domain);
                        rules.push(Value::String(format!(
                            "AND,({not_return},(NETWORK,udp),(DST-PORT,443),{clause}),REJECT"
                        )));
                    }
                    for process in &config.processes {
                        rules.push(Value::String(format!(
                            "AND,({not_return},(NETWORK,udp),(DST-PORT,443),(PROCESS-NAME,{process})),REJECT"
                        )));
                    }
                }
                for domain in &config.domains {
                    let clause = domain_clause(domain);
                    rules.push(Value::String(format!(
                        "AND,({not_return},(NETWORK,tcp),{not_loopback},{clause}),{TAP_PROXY_NAME}"
                    )));
                }
                for process in &config.processes {
                    rules.push(Value::String(format!(
                        "AND,({not_return},(NETWORK,tcp),{not_loopback},(PROCESS-NAME,{process})),{TAP_PROXY_NAME}"
                    )));
                }
            }
            TapScopeMode::AllHttp => {
                let bypass_not = build_bypass_not(&config.bypass_hosts);
                if config.block_quic {
                    let quic_rule = match bypass_not.as_deref() {
                        Some(bypass) => format!(
                            "AND,({not_return},(NETWORK,udp),(DST-PORT,443),{not_loopback},{bypass}),REJECT"
                        ),
                        None => format!(
                            "AND,({not_return},(NETWORK,udp),(DST-PORT,443),{not_loopback}),REJECT"
                        ),
                    };
                    rules.push(Value::String(quic_rule));
                }
                // Restrict AllHttp Mihomo capture to TLS ports (443, 8443): Mihomo dials
                // `type: http` outbounds via `CONNECT`, and `verge-tapd`'s CONNECT handler expects
                // an immediate TLS handshake (plaintext HTTP on 80/8080 inside CONNECT fails TLS).
                let ports = wrap_or(&["(DST-PORT,443)".to_owned(), "(DST-PORT,8443)".to_owned()]);
                let capture_rule = match bypass_not.as_deref() {
                    Some(bypass) => format!(
                        "AND,({not_return},(NETWORK,tcp),{ports},{not_loopback},{bypass}),{TAP_PROXY_NAME}"
                    ),
                    None => format!(
                        "AND,({not_return},(NETWORK,tcp),{ports},{not_loopback}),{TAP_PROXY_NAME}"
                    ),
                };
                rules.push(Value::String(capture_rule));
            }
        }
    }

    sequence(root, "rules")?.splice(..0, rules);
    Ok(())
}

/// Reserve the injected proxy name and keep private routes out of subscription groups.
pub(crate) fn prepare_proxy_injection(root: &mut Mapping, name: &str) -> Result<(), AppError> {
    let exclude = format!("^{name}$");
    for key in ["proxies", "proxy-groups"] {
        let Some(items) = root.get_mut(key).and_then(Value::as_sequence_mut) else {
            continue;
        };
        for item in items {
            if item.get("name").and_then(Value::as_str) == Some(name) {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!("Proxy name {name} is already in use"),
                ));
            }
            if key != "proxy-groups"
                || !["include-all", "include-all-proxies"]
                    .iter()
                    .any(|flag| is_yaml_truthy_flag(item.get(*flag)))
            {
                continue;
            }
            let filter = match item.get("exclude-filter").and_then(Value::as_str) {
                Some(old) if old.split('`').any(|part| part == exclude) => continue,
                Some(old) if !old.is_empty() => format!("{old}`{exclude}"),
                _ => exclude.clone(),
            };
            item["exclude-filter"] = Value::String(filter);
        }
    }
    Ok(())
}

fn is_yaml_truthy_flag(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => {
            number.as_i64().is_some_and(|value| value != 0)
                || number.as_u64().is_some_and(|value| value != 0)
                || number.as_f64().is_some_and(|value| value != 0.0)
        }
        _ => false,
    }
}

fn domain_clause(pattern: &str) -> String {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        format!("(DOMAIN-SUFFIX,{suffix})")
    } else if let Some(suffix) = pattern.strip_prefix('.') {
        format!("(DOMAIN-SUFFIX,{suffix})")
    } else {
        format!("(DOMAIN,{pattern})")
    }
}

fn process_clause(process: &str) -> String {
    format!("(PROCESS-NAME,{process})")
}

fn wrap_not(clause: &str) -> String {
    format!("(NOT,({clause}))")
}

fn wrap_or(clauses: &[String]) -> String {
    format!("(OR,({}))", clauses.join(","))
}

fn build_any_clause(clauses: &[String]) -> Option<String> {
    match clauses {
        [] => None,
        [single] => Some(single.clone()),
        many => Some(wrap_or(many)),
    }
}

fn build_bypass_not(bypass_hosts: &[String]) -> Option<String> {
    let clauses: Vec<String> = bypass_hosts
        .iter()
        .map(|host| domain_clause(host))
        .collect();
    build_any_clause(&clauses).map(|clause| wrap_not(&clause))
}

pub(crate) fn sequence<'a>(
    root: &'a mut Mapping,
    key: &str,
) -> Result<&'a mut Vec<Value>, AppError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tap::TapCaptureConfig;

    fn base_root() -> Mapping {
        serde_yaml::from_str::<Value>(
            r#"
proxies:
  - name: HK-01
    type: ss
    server: example.com
    port: 443
proxy-groups:
  - name: Auto
    type: url-test
    include-all: true
  - name: Select
    type: select
    include-all-proxies: true
    exclude-filter: "^Verge-Tailscale$"
  - name: Manual
    type: select
    proxies:
      - HK-01
rules:
  - MATCH,Auto
"#,
        )
        .unwrap()
        .as_mapping()
        .unwrap()
        .clone()
    }

    fn rule_strings(root: &Mapping) -> Vec<String> {
        root.get(Value::String("rules".into()))
            .and_then(Value::as_sequence)
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn targeted_mode_injects_listener_proxy_exclusions_and_quic_rules() {
        let mut root = base_root();
        let injection = TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port: 18787,
            return_port: 18788,
            config: TapCaptureConfig {
                scope_mode: TapScopeMode::Targeted,
                upstream_mode: TapUpstreamMode::MihomoLoopback,
                domains: vec![
                    "  *.example.com  ".into(),
                    ".internal.dev".into(),
                    "api.openai.com".into(),
                    "   ".into(),
                ],
                processes: vec!["curl".into(), "Google Chrome".into()],
                bypass_hosts: vec![],
                block_quic: true,
                clear_on_start: true,
                storage_mb: 256,
            },
        };

        inject(&mut root, &injection).unwrap();

        let listeners = root
            .get(Value::String("listeners".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(listeners.len(), 1);
        assert_eq!(
            listeners[0].get("name").and_then(Value::as_str),
            Some("verge-tap-return")
        );
        assert_eq!(
            listeners[0].get("listen").and_then(Value::as_str),
            Some("127.0.0.1")
        );
        assert_eq!(
            listeners[0].get("port").and_then(Value::as_u64),
            Some(18788)
        );

        let proxies = root
            .get(Value::String("proxies".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(proxies.len(), 2);
        assert_eq!(
            proxies[1].get("name").and_then(Value::as_str),
            Some("Verge-Tap")
        );
        assert_eq!(proxies[1].get("port").and_then(Value::as_u64), Some(18787));

        let groups = root
            .get(Value::String("proxy-groups".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(
            groups[0].get("exclude-filter").and_then(Value::as_str),
            Some("^Verge-Tap$")
        );
        assert_eq!(
            groups[1].get("exclude-filter").and_then(Value::as_str),
            Some("^Verge-Tailscale$`^Verge-Tap$")
        );
        assert!(groups[2].get("exclude-filter").is_none());

        let rules = rule_strings(&root);
        assert_eq!(
            rules,
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(DOMAIN-SUFFIX,example.com)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(DOMAIN-SUFFIX,internal.dev)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(DOMAIN,api.openai.com)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(PROCESS-NAME,curl)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(PROCESS-NAME,Google Chrome)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN-SUFFIX,example.com)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN-SUFFIX,internal.dev)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN,api.openai.com)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(PROCESS-NAME,curl)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(PROCESS-NAME,Google Chrome)),Verge-Tap",
                "MATCH,Auto",
            ]
        );
    }

    #[test]
    fn all_http_mode_handles_no_single_and_multiple_bypass_hosts_and_quic_toggle() {
        let mut no_bypass = base_root();
        inject(
            &mut no_bypass,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 19001,
                return_port: 19002,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::AllHttp,
                    bypass_hosts: vec![],
                    block_quic: false,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&no_bypass),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(OR,((DST-PORT,443),(DST-PORT,8443))),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve)))),Verge-Tap",
                "MATCH,Auto",
            ]
        );

        let mut single_bypass = base_root();
        inject(
            &mut single_bypass,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 19001,
                return_port: 19002,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::AllHttp,
                    bypass_hosts: vec!["bank.example.com".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&single_bypass),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((DOMAIN,bank.example.com)))),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(OR,((DST-PORT,443),(DST-PORT,8443))),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((DOMAIN,bank.example.com)))),Verge-Tap",
                "MATCH,Auto",
            ]
        );

        let mut multi_bypass = base_root();
        inject(
            &mut multi_bypass,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 19001,
                return_port: 19002,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::AllHttp,
                    bypass_hosts: vec!["bank.example.com".into(), "*.apple.com".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&multi_bypass),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((OR,((DOMAIN,bank.example.com),(DOMAIN-SUFFIX,apple.com)))))),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(OR,((DST-PORT,443),(DST-PORT,8443))),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((OR,((DOMAIN,bank.example.com),(DOMAIN-SUFFIX,apple.com)))))),Verge-Tap",
                "MATCH,Auto",
            ]
        );
    }

    #[test]
    fn detects_proxy_group_and_listener_name_conflicts() {
        let injection = TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port: 18001,
            return_port: 18002,
            config: TapCaptureConfig::default(),
        };

        let mut proxy_conflict: Mapping = serde_yaml::from_str::<Value>(
            r#"
proxies:
  - name: Verge-Tap
    type: http
    server: 127.0.0.1
    port: 8888
"#,
        )
        .unwrap()
        .as_mapping()
        .unwrap()
        .clone();
        assert_eq!(
            inject(&mut proxy_conflict, &injection).unwrap_err().code,
            ErrorCode::Conflict
        );

        let mut group_conflict: Mapping = serde_yaml::from_str::<Value>(
            r#"
proxy-groups:
  - name: Verge-Tap
    type: select
    proxies: [DIRECT]
"#,
        )
        .unwrap()
        .as_mapping()
        .unwrap()
        .clone();
        assert_eq!(
            inject(&mut group_conflict, &injection).unwrap_err().code,
            ErrorCode::Conflict
        );

        let mut listener_conflict: Mapping = serde_yaml::from_str::<Value>(
            r#"
listeners:
  - name: verge-tap-return
    type: http
    listen: 127.0.0.1
    port: 9999
"#,
        )
        .unwrap()
        .as_mapping()
        .unwrap()
        .clone();
        assert_eq!(
            inject(&mut listener_conflict, &injection).unwrap_err().code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn rejects_invalid_rule_tokens_before_mutating_config() {
        for bad in [
            "example.com,DIRECT",
            "example.com)",
            "(example.com",
            "example.com\nMATCH,DIRECT",
            "example.com\0",
        ] {
            let mut root = base_root();
            let before = root.clone();
            let err = inject(
                &mut root,
                &TapRuntimeInjection {
                    diagnostic_intersection: false,
                    tap_proxy_port: 18001,
                    return_port: 18002,
                    config: TapCaptureConfig {
                        domains: vec![bad.into()],
                        ..TapCaptureConfig::default()
                    },
                },
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert_eq!(root, before);
        }
    }

    #[test]
    fn numeric_include_all_flags_append_verge_tap_exclude_filter() {
        let mut root: Mapping = serde_yaml::from_str::<Value>(
            r#"
proxies:
  - name: HK-01
    type: ss
    server: example.com
    port: 443
proxy-groups:
  - name: NumericEnabled
    type: select
    include-all: 1
  - name: NumericProxiesEnabled
    type: url-test
    include-all-proxies: 2
  - name: NumericDisabled
    type: select
    include-all: 0
    include-all-proxies: 0
rules:
  - MATCH,NumericEnabled
"#,
        )
        .unwrap()
        .as_mapping()
        .unwrap()
        .clone();

        inject(
            &mut root,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 18001,
                return_port: 18002,
                config: TapCaptureConfig::default(),
            },
        )
        .unwrap();

        let groups = root
            .get(Value::String("proxy-groups".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(
            groups[0].get("exclude-filter").and_then(Value::as_str),
            Some("^Verge-Tap$")
        );
        assert_eq!(
            groups[1].get("exclude-filter").and_then(Value::as_str),
            Some("^Verge-Tap$")
        );
        assert!(groups[2].get("exclude-filter").is_none());
    }

    #[test]
    fn direct_upstream_mode_keeps_return_listener_and_prepends_in_name_direct_rule() {
        let mut root = base_root();
        let injection = TapRuntimeInjection {
            diagnostic_intersection: false,
            tap_proxy_port: 18787,
            return_port: 18788,
            config: TapCaptureConfig {
                scope_mode: TapScopeMode::Targeted,
                upstream_mode: TapUpstreamMode::Direct,
                domains: vec!["api.example.net".into(), "*.example.com".into()],
                processes: vec!["curl".into()],
                bypass_hosts: vec![],
                block_quic: true,
                clear_on_start: true,
                storage_mb: 256,
            },
        };

        inject(&mut root, &injection).unwrap();

        let listeners = root
            .get(Value::String("listeners".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(listeners.len(), 1);
        assert_eq!(
            listeners[0].get("name").and_then(Value::as_str),
            Some("verge-tap-return")
        );
        assert_eq!(
            listeners[0].get("port").and_then(Value::as_u64),
            Some(18788)
        );
        let proxies = root
            .get(Value::String("proxies".into()))
            .and_then(Value::as_sequence)
            .unwrap();
        assert_eq!(proxies.len(), 2);
        assert_eq!(
            proxies[1].get("name").and_then(Value::as_str),
            Some("Verge-Tap")
        );

        let rules = rule_strings(&root);
        assert_eq!(
            rules,
            vec![
                "IN-NAME,verge-tap-return,DIRECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(DOMAIN,api.example.net)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(DOMAIN-SUFFIX,example.com)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(PROCESS-NAME,curl)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN,api.example.net)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN-SUFFIX,example.com)),Verge-Tap",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(PROCESS-NAME,curl)),Verge-Tap",
                "MATCH,Auto",
            ]
        );

        let mut all_http_root = base_root();
        inject(
            &mut all_http_root,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::AllHttp,
                    upstream_mode: TapUpstreamMode::Direct,
                    bypass_hosts: vec!["bank.example.com".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&all_http_root),
            vec![
                "IN-NAME,verge-tap-return,DIRECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((DOMAIN,bank.example.com)))),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(OR,((DST-PORT,443),(DST-PORT,8443))),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(NOT,((DOMAIN,bank.example.com)))),Verge-Tap",
                "MATCH,Auto",
            ]
        );
    }

    #[test]
    fn rejects_zero_or_colliding_tap_ports() {
        let mut root = base_root();
        let err = inject(
            &mut root,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 18787,
                return_port: 0,
                config: TapCaptureConfig::default(),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        let err = inject(
            &mut root,
            &TapRuntimeInjection {
                diagnostic_intersection: false,
                tap_proxy_port: 18787,
                return_port: 18787,
                config: TapCaptureConfig {
                    upstream_mode: TapUpstreamMode::Direct,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn diagnostic_intersection_routes_single_and_multi_domain_process_intersection() {
        let mut single = base_root();
        inject(
            &mut single,
            &TapRuntimeInjection {
                diagnostic_intersection: true,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::Targeted,
                    upstream_mode: TapUpstreamMode::MihomoLoopback,
                    domains: vec!["api.openai.com".into()],
                    processes: vec!["curl".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&single),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN,api.openai.com),(PROCESS-NAME,curl)),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN,api.openai.com),(PROCESS-NAME,curl)),Verge-Tap",
                "MATCH,Auto",
            ]
        );

        let mut multi = base_root();
        inject(
            &mut multi,
            &TapRuntimeInjection {
                diagnostic_intersection: true,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::Targeted,
                    upstream_mode: TapUpstreamMode::Direct,
                    domains: vec![
                        "  *.example.com  ".into(),
                        ".internal.dev".into(),
                        "api.openai.com".into(),
                        "api.openai.com".into(),
                        "   ".into(),
                    ],
                    processes: vec!["curl".into(), "Google Chrome".into(), "curl".into()],
                    bypass_hosts: vec!["bank.example.com".into(), "*.apple.com".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&multi),
            vec![
                "IN-NAME,verge-tap-return,DIRECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(OR,((DOMAIN-SUFFIX,example.com),(DOMAIN-SUFFIX,internal.dev),(DOMAIN,api.openai.com))),(OR,((PROCESS-NAME,curl),(PROCESS-NAME,Google Chrome))),(NOT,((OR,((DOMAIN,bank.example.com),(DOMAIN-SUFFIX,apple.com)))))),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(OR,((DOMAIN-SUFFIX,example.com),(DOMAIN-SUFFIX,internal.dev),(DOMAIN,api.openai.com))),(OR,((PROCESS-NAME,curl),(PROCESS-NAME,Google Chrome))),(NOT,((OR,((DOMAIN,bank.example.com),(DOMAIN-SUFFIX,apple.com)))))),Verge-Tap",
                "MATCH,Auto",
            ]
        );
    }

    #[test]
    fn diagnostic_intersection_supports_single_dimension_domain_or_process_only() {
        let mut domain_only = base_root();
        inject(
            &mut domain_only,
            &TapRuntimeInjection {
                diagnostic_intersection: true,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::Targeted,
                    domains: vec!["*.example.com".into()],
                    processes: vec![],
                    block_quic: false,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&domain_only),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(DOMAIN-SUFFIX,example.com)),Verge-Tap",
                "MATCH,Auto",
            ]
        );

        let mut process_only = base_root();
        inject(
            &mut process_only,
            &TapRuntimeInjection {
                diagnostic_intersection: true,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::Targeted,
                    domains: vec![],
                    processes: vec!["curl".into(), "node".into()],
                    block_quic: true,
                    ..TapCaptureConfig::default()
                },
            },
        )
        .unwrap();
        assert_eq!(
            rule_strings(&process_only),
            vec![
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,udp),(DST-PORT,443),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(OR,((PROCESS-NAME,curl),(PROCESS-NAME,node)))),REJECT",
                "AND,((NOT,((IN-NAME,verge-tap-return))),(NETWORK,tcp),(NOT,((IP-CIDR,127.0.0.0/8,no-resolve))),(NOT,((IP-CIDR6,::1/128,no-resolve))),(OR,((PROCESS-NAME,curl),(PROCESS-NAME,node)))),Verge-Tap",
                "MATCH,Auto",
            ]
        );
    }

    #[test]
    fn diagnostic_intersection_rejects_broadening_or_empty_configs_without_mutating() {
        for bad_config in [
            TapCaptureConfig {
                scope_mode: TapScopeMode::AllHttp,
                domains: vec!["api.example.com".into()],
                processes: vec!["curl".into()],
                ..TapCaptureConfig::default()
            },
            TapCaptureConfig {
                scope_mode: TapScopeMode::Targeted,
                domains: vec![],
                processes: vec![],
                ..TapCaptureConfig::default()
            },
            TapCaptureConfig {
                scope_mode: TapScopeMode::Targeted,
                domains: vec!["   ".into()],
                processes: vec!["\t".into()],
                ..TapCaptureConfig::default()
            },
        ] {
            let mut root = base_root();
            let before = root.clone();
            let err = inject(
                &mut root,
                &TapRuntimeInjection {
                    diagnostic_intersection: true,
                    tap_proxy_port: 18787,
                    return_port: 18788,
                    config: bad_config,
                },
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert_eq!(root, before);
        }
    }

    #[test]
    #[ignore = "requires VERGE_TEST_MIHOMO_PATH"]
    fn live_tap_diagnostic_rules_parse_in_mihomo() {
        let binary = std::env::var_os("VERGE_TEST_MIHOMO_PATH").unwrap();
        let dir = std::env::temp_dir().join(format!(
            "verge-tap-parse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut root: Mapping =
            serde_yaml::from_str("mode: rule\nrules: ['MATCH,DIRECT']\n").unwrap();
        inject(
            &mut root,
            &TapRuntimeInjection {
                diagnostic_intersection: true,
                tap_proxy_port: 18787,
                return_port: 18788,
                config: TapCaptureConfig {
                    domains: vec!["api.example.com".into(), "*.example.net".into()],
                    processes: vec!["curl".into(), "test-client".into()],
                    bypass_hosts: vec![".private.example.net".into()],
                    ..Default::default()
                },
            },
        )
        .unwrap();
        let yaml = dir.join("config.yaml");
        std::fs::write(&yaml, serde_yaml::to_string(&root).unwrap()).unwrap();
        let result = std::process::Command::new(binary)
            .arg("-t")
            .arg("-d")
            .arg(&dir)
            .arg("-f")
            .arg(&yaml)
            .output()
            .unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(
            result.status.success(),
            "Mihomo rejected the generated rules: {result:?}"
        );
    }
}

#[cfg(test)]
mod live;
