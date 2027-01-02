use super::*;
use crate::{
    domain::{ErrorCode, ProxySnapshot, RunMode, RuntimeCommandOutput},
    ipc::frame,
    ui::{CoreStatus, UiResponse, UiState},
};
use serde_json::json;

#[test]
fn proxy_delay_provider_is_optional_on_the_wire() {
    use crate::domain::{ProxyDetails, RuntimeCommand};

    let legacy = json!({
        "type": "test_proxy_delay", "proxy": "Local",
        "url": "https://example.invalid/check", "timeout_ms": 3000
    });
    let command: RuntimeCommand = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(command).unwrap(), legacy);

    let mut details: ProxyDetails = serde_json::from_value(json!({"kind":"Direct"})).unwrap();
    assert_eq!(details.provider, None);
    assert!(
        serde_json::to_value(&details)
            .unwrap()
            .get("provider")
            .is_none()
    );
    details.provider = Some("Feed".into());
    let wire = serde_json::to_value(&details).unwrap();
    assert_eq!(
        serde_json::from_value::<ProxyDetails>(wire).unwrap(),
        details
    );
}

#[test]
fn helper_status_new_fields_are_additive_for_legacy_wire_readers() {
    use crate::domain::{HelperIncompatibilityReason, HelperStatus};

    let legacy_ready = json!({"state": "ready", "protocol_version": 3});
    assert_eq!(
        serde_json::from_value::<HelperStatus>(legacy_ready).unwrap(),
        HelperStatus::Ready {
            protocol_version: 3,
            helper_version: None,
            bundled_version: None,
            upgrade_available: false,
        }
    );

    let legacy_incompat = json!({"state": "incompatible", "message": "old helper"});
    assert_eq!(
        serde_json::from_value::<HelperStatus>(legacy_incompat).unwrap(),
        HelperStatus::Incompatible {
            message: "old helper".into(),
            reason: None,
            protocol_version: None,
            helper_version: None,
        }
    );

    let rich_ready = HelperStatus::Ready {
        protocol_version: 3,
        helper_version: Some("0.0.9".into()),
        bundled_version: Some("0.1.0".into()),
        upgrade_available: true,
    };
    let wire_ready = serde_json::to_value(&rich_ready).unwrap();
    assert_eq!(
        serde_json::from_value::<HelperStatus>(wire_ready).unwrap(),
        rich_ready
    );

    let rich_incompat = HelperStatus::Incompatible {
        message: "dir mismatch".into(),
        reason: Some(HelperIncompatibilityReason::DataDirMismatch),
        protocol_version: Some(3),
        helper_version: Some("0.1.0".into()),
    };
    let wire_incompat = serde_json::to_value(&rich_incompat).unwrap();
    assert_eq!(
        serde_json::from_value::<HelperStatus>(wire_incompat).unwrap(),
        rich_incompat
    );
}

#[test]
fn log_source_is_additive_for_existing_clients_and_daemons() {
    use crate::domain::{LogEvent, LogSource};
    let legacy = json!({"type":"info","payload":"ready"});
    let mut event: LogEvent = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(event.source, LogSource::Mihomo);
    event.source = LogSource::App;
    let mut wire = serde_json::to_value(&event).unwrap();
    assert_eq!(wire["source"], "app");
    assert_eq!(
        serde_json::from_value::<LogEvent>(wire.clone()).unwrap(),
        event
    );
    wire.as_object_mut().unwrap().remove("source");
    assert_eq!(wire, legacy);
}

#[test]
fn hello_requires_channel_and_maintenance_fields() {
    let message: DaemonMessage = serde_json::from_value(json!({"Hello": {
        "protocol_version": 7, "app_version": "0.1.0", "maintenance": false,
        "channel": "stable"
    }}))
    .unwrap();
    assert!(matches!(
        message,
        DaemonMessage::Hello {
            maintenance: false,
            channel,
            agent: false,
            ..
        } if channel == "stable"
    ));
    let agent_hello: DaemonMessage = serde_json::from_value(json!({"Hello": {
        "protocol_version": 10, "app_version": "0.1.0", "maintenance": false,
        "channel": "stable", "agent": true
    }}))
    .unwrap();
    assert!(matches!(
        agent_hello,
        DaemonMessage::Hello {
            maintenance: false,
            agent: true,
            ..
        }
    ));
    for missing in ["channel", "maintenance"] {
        let mut hello = json!({"Hello": {
            "protocol_version": 7, "app_version": "0.1.0", "maintenance": false,
            "channel": "stable"
        }});
        hello["Hello"].as_object_mut().unwrap().remove(missing);
        assert!(serde_json::from_value::<DaemonMessage>(hello).is_err());
    }
}

/// Wire fixtures are intentionally independent of the Rust serializer under test.
#[test]
fn future_error_code_keeps_the_response_and_does_not_mark_core_offline() {
    let mut bytes = Vec::new();
    frame::write_message(
        &mut bytes,
        &json!({
            "Response": {
                "request_id": 17, "operation_id": 9,
                "response": {"Runtime": {
                    "request": {"type": "get_mode"},
                    "result": {"Err": {
                        "code": "future_controller_busy", "message": "Retry shortly",
                        "retry_after_ms": 100
                    }}
                }},
                "future_metadata": {"source": "daemon"}
            }
        }),
    )
    .unwrap();
    let ClientMessage::Response(envelope) = frame::read_message(&mut bytes.as_slice()).unwrap()
    else {
        panic!("expected response");
    };
    assert_eq!(envelope.request_id, Some(17));
    assert_eq!(envelope.operation_id, Some(9));
    let mut state = UiState::default();
    state.core_status = CoreStatus::Running;
    state.apply_response_envelope(*envelope);
    let error = state.last_error.unwrap();
    assert_eq!(error.code, ErrorCode::Unknown);
    assert_eq!(error.message, "Retry shortly");
    assert_eq!(state.core_status, CoreStatus::Running);
}

#[test]
fn optional_node_metadata_can_be_absent_or_extended() {
    let minimal = json!({
        "groups": [{"name": "Route", "kind": "Selector", "members": ["Node"]}],
        "proxies": {"Node": {"kind": "VLESS"}}
    });
    let snapshot: ProxySnapshot = serde_json::from_value(minimal.clone()).unwrap();
    let node = &snapshot.proxies["Node"];
    assert_eq!(node.kind, "VLESS");
    assert_eq!(node.udp, None);
    assert!(!node.xudp && !node.tfo && !node.mptcp && !node.smux && !node.hidden);
    assert_eq!(node.delay, None);
    assert_eq!(node.selected, None);
    assert_eq!(node.tailscale_exit_node, None);
    assert_eq!(snapshot.groups[0].selected, None);

    let mut future = minimal;
    future["proxies"]["Node"]["future_capability"] = json!({"enabled": true});
    future["future_snapshot_metadata"] = json!(42);
    assert_eq!(
        serde_json::from_value::<ProxySnapshot>(future).unwrap(),
        snapshot
    );

    let ts_fixture = json!({
        "groups": [],
        "proxies": {
            "Verge-Tailscale": {"kind": "Tailscale", "tailscale_exit_node": false},
            "Office-Exit": {"kind": "Tailscale", "tailscale_exit_node": true}
        }
    });
    let ts_snapshot: ProxySnapshot = serde_json::from_value(ts_fixture).unwrap();
    assert_eq!(
        ts_snapshot.proxies["Verge-Tailscale"].tailscale_exit_node,
        Some(false)
    );
    assert_eq!(
        ts_snapshot.proxies["Office-Exit"].tailscale_exit_node,
        Some(true)
    );
}

#[test]
fn older_mode_response_and_future_fields_decode_identically() {
    let old = json!({"Response": {
        "request_id": 1, "operation_id": 1,
        "response": {"Runtime": {
            "request": {"type": "get_mode"}, "result": {"Ok": {"output": {"type": "mode", "value": "rule"}, "summary": "loaded"}}
        }}
    }});
    let mut future = old.clone();
    future["Response"]["response"]["Runtime"]["result"]["Ok"]["future_metadata"] = json!(true);
    for fixture in [old, future] {
        let ClientMessage::Response(envelope) = serde_json::from_value(fixture).unwrap() else {
            panic!("expected response")
        };
        let UiResponse::Runtime {
            result: Ok(result), ..
        } = envelope.response
        else {
            panic!("expected runtime result")
        };
        assert_eq!(result.output, RuntimeCommandOutput::Mode(RunMode::Rule));
    }
}

#[test]
fn missing_required_fields_and_unknown_commands_are_still_rejected() {
    assert!(serde_json::from_value::<crate::domain::ProxyDetails>(json!({"udp": true})).is_err());
    assert!(
        serde_json::from_value::<crate::domain::AppError>(json!({"code": "future_error"})).is_err()
    );
    assert!(
        serde_json::from_value::<crate::domain::AppError>(json!({"message": "missing code"}))
            .is_err()
    );
    assert!(
        serde_json::from_value::<crate::domain::RuntimeCommand>(json!({"type": "future_command"}))
            .is_err()
    );
    assert!(
        serde_json::from_value::<crate::domain::RuntimeCommand>(
            json!({"type": "select_proxy", "group": "Route"})
        )
        .is_err()
    );
}

#[test]
fn known_error_codes_keep_their_wire_names() {
    for (name, code) in [
        ("invalid_input", ErrorCode::InvalidInput),
        ("not_found", ErrorCode::NotFound),
        ("conflict", ErrorCode::Conflict),
        ("permission_denied", ErrorCode::PermissionDenied),
        ("validation_failed", ErrorCode::ValidationFailed),
        ("storage_failed", ErrorCode::StorageFailed),
        ("platform_failed", ErrorCode::PlatformFailed),
        ("core_unavailable", ErrorCode::CoreUnavailable),
        ("core_rejected_config", ErrorCode::CoreRejectedConfig),
        ("request_timeout", ErrorCode::RequestTimeout),
        ("proxy_delay_failed", ErrorCode::ProxyDelayFailed),
    ] {
        assert_eq!(
            serde_json::from_value::<ErrorCode>(json!(name)).unwrap(),
            code
        );
        assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
    }
}

#[test]
fn welcome_handles_optional_capabilities_and_unknown_additions() {
    let old = json!({"Welcome": {
        "protocol_version": 7,
        "initial": {
            "profiles": [], "selected_profile": null, "runtime_settings": null,
            "application_settings": {"settings": {"theme": "dark", "language": "zh-CN", "log_limit": 2000}, "data_directory": "/tmp/test"}
        }
    }});
    let ClientMessage::Welcome { initial, .. } = serde_json::from_value(old.clone()).unwrap()
    else {
        panic!("expected welcome")
    };
    assert!(initial.capabilities.is_empty());
    assert!(initial.traffic_history.is_empty());
    assert_eq!(initial.traffic_peak_up, 0);
    assert_eq!(initial.traffic_peak_down, 0);
    assert_eq!(initial.traffic_total_up, 0);
    assert_eq!(initial.traffic_total_down, 0);
    assert!(initial.closed_connections.is_empty());
    assert_eq!(
        *initial.application_settings.settings.system_proxy,
        crate::domain::SystemProxySettings::default()
    );
    assert_eq!(
        initial.application_settings.settings.tap,
        crate::domain::TapCaptureConfig::default()
    );
    let mut future = old;
    future["Welcome"]["initial"]["capabilities"] = json!(["future_unknown_capability"]);
    let ClientMessage::Welcome { initial, .. } = serde_json::from_value(future).unwrap() else {
        panic!("expected welcome")
    };
    assert_eq!(initial.capabilities, ["future_unknown_capability"]);
    assert_eq!(PROTOCOL_VERSION, 13);
}

#[test]
fn system_proxy_set_enabled_requires_a_value() {
    use crate::domain::SystemProxyCommand;
    let unified: SystemProxyCommand =
        serde_json::from_value(json!({"type": "set_enabled", "enabled": true})).unwrap();
    assert!(matches!(
        unified,
        SystemProxyCommand::SetEnabled { enabled: true }
    ));
    assert!(serde_json::from_value::<SystemProxyCommand>(json!({"type": "set_enabled"})).is_err());
}

#[test]
fn application_settings_without_tap_defaults_cleanly() {
    let legacy = json!({
        "theme": "dark",
        "language": "zh-CN",
        "log_limit": 500
    });
    let decoded: crate::domain::ApplicationSettings = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.tap, crate::domain::TapCaptureConfig::default());
    assert_eq!(decoded.accent_color, None);
    decoded.validate().unwrap();
}

#[test]
fn application_settings_accent_color_round_trips_and_rejects_invalid_hex() {
    let payload = json!({
        "theme": "light",
        "accent_color": "#3B6CB7",
        "language": "en",
        "log_limit": 500
    });
    let decoded: crate::domain::ApplicationSettings = serde_json::from_value(payload).unwrap();
    assert_eq!(
        decoded.accent_color,
        Some(crate::domain::AccentColor::from_rgb_u32(0x3b6cb7))
    );
    decoded.validate().unwrap();
    let encoded = serde_json::to_value(&decoded).unwrap();
    assert_eq!(encoded["accent_color"], json!("#3b6cb7"));

    let invalid = json!({
        "theme": "light",
        "accent_color": "#123",
        "language": "en",
        "log_limit": 500
    });
    assert!(serde_json::from_value::<crate::domain::ApplicationSettings>(invalid).is_err());
}

#[test]
fn initial_snapshot_and_pinned_rule_stay_backward_and_forward_compatible_for_profile_merge_v1() {
    // Legacy daemon snapshot without profile-merge fields decodes cleanly with None defaults.
    let legacy_snapshot = json!({
        "capabilities": ["merge_preview", "pin_route"],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert_eq!(decoded_legacy.active_profile_merge_enabled, None);
    assert_eq!(PROTOCOL_VERSION, 13);
    assert_eq!(decoded_legacy.profile_merges_enabled, None);

    // v13 daemon snapshot with optional pipeline fields + future metadata decodes cleanly.
    let newer_snapshot = json!({
        "capabilities": [AUTOMATION_V1, CLI_MCP_V1, MCP_HTTP_V1, TAP_MITM_V1, TUN_RECOVERY_V1],
        "profiles": [],
        "selected_profile": "dog1",
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null,
        "active_profile_merge_enabled": true,
        "profile_merges_enabled": ["dog1"],
        "future_profile_merge_field": {"v": 2}
    });
    let decoded_newer: InitialSnapshot = serde_json::from_value(newer_snapshot).unwrap();
    assert_eq!(decoded_newer.active_profile_merge_enabled, Some(true));
    assert_eq!(
        decoded_newer.profile_merges_enabled,
        Some(vec![ProfileId::parse("dog1").unwrap()])
    );

    // PinnedRule decodes both legacy (no profile_id) and newer (with profile_id) wire payloads.
    let legacy_pinned = json!({
        "type": "pinned_rule",
        "value": {"rule": "DOMAIN,example.com,DIRECT"}
    });
    let decoded_legacy_pin: crate::domain::AppCommandOutput =
        serde_json::from_value(legacy_pinned).unwrap();
    assert_eq!(
        decoded_legacy_pin,
        crate::domain::AppCommandOutput::PinnedRule {
            rule: "DOMAIN,example.com,DIRECT".into(),
            profile_id: None,
            enabled: None,
        }
    );

    let newer_pinned = json!({
        "type": "pinned_rule",
        "value": {
            "rule": "DOMAIN,example.com,DIRECT",
            "profile_id": "dog1",
            "enabled": true,
            "future_extra": true
        }
    });
    let decoded_newer_pin: crate::domain::AppCommandOutput =
        serde_json::from_value(newer_pinned).unwrap();
    assert_eq!(
        decoded_newer_pin,
        crate::domain::AppCommandOutput::PinnedRule {
            rule: "DOMAIN,example.com,DIRECT".into(),
            profile_id: Some(ProfileId::parse("dog1").unwrap()),
            enabled: Some(true),
        }
    );
}

#[test]
fn initial_snapshot_and_tap_rules_commands_stay_compatible_for_tap_offline_rules_v1() {
    // Legacy daemon snapshot without TAP_OFFLINE_RULES_V1 decodes cleanly and omits the capability.
    let legacy_snapshot = json!({
        "capabilities": [TAP_MITM_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert!(
        decoded_legacy
            .capabilities
            .iter()
            .any(|cap| cap == TAP_MITM_V1)
    );
    // v13 daemon snapshot with TAP_MITM_V1 natively supports offline Tap rules.
    let newer_snapshot = json!({
        "capabilities": [TAP_MITM_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_newer: InitialSnapshot = serde_json::from_value(newer_snapshot).unwrap();
    assert!(
        decoded_newer
            .capabilities
            .iter()
            .any(|cap| cap == TAP_MITM_V1)
    );

    // TapCommand::GetRules, UpdateRules, and TapCommandOutput::Rules round-trip over JSON cleanly.
    let ruleset = crate::domain::TapRuleset {
        groups: vec![crate::tap::TapRuleGroup {
            id: "g1".into(),
            name: "Rules".into(),
            enabled: true,
            source: "api.example.com resDelay://300".into(),
        }],
        values: std::collections::BTreeMap::from([("v".into(), "1".into())]),
        breakpoints: vec![crate::tap::TapBreakpointRule {
            id: "bp1".into(),
            pattern: "api.example.com/pay".into(),
            stage: "request".into(),
            enabled: true,
        }],
    };
    let get_wire = serde_json::to_value(crate::domain::TapCommand::GetRules).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::TapCommand>(get_wire).unwrap(),
        crate::domain::TapCommand::GetRules
    );
    let update_wire = serde_json::to_value(crate::domain::TapCommand::UpdateRules {
        ruleset: ruleset.clone(),
    })
    .unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::TapCommand>(update_wire).unwrap(),
        crate::domain::TapCommand::UpdateRules {
            ruleset: ruleset.clone(),
        }
    );
    let out_wire =
        serde_json::to_value(crate::domain::TapCommandOutput::Rules(ruleset.clone())).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::TapCommandOutput>(out_wire).unwrap(),
        crate::domain::TapCommandOutput::Rules(ruleset)
    );
}

#[test]
fn initial_snapshot_and_merge_toggle_commands_stay_compatible_for_merge_toggle_v1() {
    // Snapshot omitting optional global_merge_enabled decodes cleanly.
    let minimal_snapshot = json!({
        "capabilities": [AUTOMATION_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_minimal: InitialSnapshot = serde_json::from_value(minimal_snapshot).unwrap();
    assert_eq!(decoded_minimal.global_merge_enabled, None);

    // v13 daemon snapshot with explicit global_merge_enabled decodes cleanly.
    let newer_snapshot = json!({
        "capabilities": [AUTOMATION_V1, CLI_MCP_V1, MCP_HTTP_V1, TAP_MITM_V1, TUN_RECOVERY_V1],
        "profiles": [],
        "selected_profile": "dog1",
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null,
        "global_merge_enabled": false,
        "active_profile_merge_enabled": false,
        "profile_merges_enabled": [],
        "future_merge_toggle_field": {"v": 2}
    });
    let decoded_newer: InitialSnapshot = serde_json::from_value(newer_snapshot).unwrap();
    assert_eq!(decoded_newer.global_merge_enabled, Some(false));
    assert_eq!(decoded_newer.active_profile_merge_enabled, Some(false));

    // SetMergeEnabled and SetProfileMergeEnabled round-trip cleanly over JSON.
    let global_cmd = crate::domain::AppCommand::SetMergeEnabled { enabled: false };
    let global_wire = serde_json::to_value(&global_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommand>(global_wire).unwrap(),
        global_cmd
    );

    let profile_cmd = crate::domain::AppCommand::SetProfileMergeEnabled {
        id: ProfileId::parse("dog1").unwrap(),
        enabled: true,
    };
    let profile_wire = serde_json::to_value(&profile_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommand>(profile_wire).unwrap(),
        profile_cmd
    );

    // MergeConfigYaml and ProfileMergeConfigYaml decode both legacy (without enabled) and newer payloads.
    let legacy_merge = json!({
        "type": "merge_config_yaml",
        "value": {"yaml": "rules: []\n"}
    });
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommandOutput>(legacy_merge).unwrap(),
        crate::domain::AppCommandOutput::MergeConfigYaml {
            yaml: "rules: []\n".into(),
            enabled: None,
        }
    );
    let newer_merge = json!({
        "type": "merge_config_yaml",
        "value": {"yaml": "rules: []\n", "enabled": false}
    });
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommandOutput>(newer_merge).unwrap(),
        crate::domain::AppCommandOutput::MergeConfigYaml {
            yaml: "rules: []\n".into(),
            enabled: Some(false),
        }
    );
    let legacy_profile_merge = json!({
        "type": "profile_merge_config_yaml",
        "value": {"id": "dog1", "yaml": "rules: []\n"}
    });
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommandOutput>(legacy_profile_merge).unwrap(),
        crate::domain::AppCommandOutput::ProfileMergeConfigYaml {
            id: ProfileId::parse("dog1").unwrap(),
            yaml: "rules: []\n".into(),
            enabled: None,
        }
    );
    let newer_profile_merge = json!({
        "type": "profile_merge_config_yaml",
        "value": {"id": "dog1", "yaml": "rules: []\n", "enabled": false}
    });
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommandOutput>(newer_profile_merge).unwrap(),
        crate::domain::AppCommandOutput::ProfileMergeConfigYaml {
            id: ProfileId::parse("dog1").unwrap(),
            yaml: "rules: []\n".into(),
            enabled: Some(false),
        }
    );
}

#[test]
fn initial_snapshot_and_tun_recovery_events_stay_backward_and_forward_compatible() {
    let legacy_snapshot = json!({
        "capabilities": [TAP_MITM_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert_eq!(decoded_legacy.tun_failure_alert, None);
    assert!(
        !decoded_legacy
            .capabilities
            .iter()
            .any(|cap| cap == TUN_RECOVERY_V1)
    );

    let alert = crate::domain::TunFailureAlert {
        id: 7,
        reason: crate::domain::TunFailureReason::HelperDisconnected,
        initial_detail: "Privileged helper lease disconnected".into(),
        last_error: "Privileged helper is not installed".into(),
        attempts: 3,
        backoff_seconds: vec![1, 3, 5],
        occurred_at: 1_735_280_000,
        diagnostics: "Verge TUN Recovery Failure Diagnostics (Redacted)\n".into(),
    };
    let newer_snapshot = json!({
        "capabilities": [TAP_MITM_V1, TUN_RECOVERY_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null,
        "tun_failure_alert": alert,
        "future_tun_field": true
    });
    let decoded_newer: InitialSnapshot = serde_json::from_value(newer_snapshot).unwrap();
    assert_eq!(decoded_newer.tun_failure_alert.as_ref(), Some(&alert));
    assert!(
        decoded_newer
            .capabilities
            .iter()
            .any(|cap| cap == TUN_RECOVERY_V1)
    );

    let event_set = RealtimeEvent::TunFailureAlert(Some(alert));
    let event_set_wire = serde_json::to_value(&event_set).unwrap();
    assert_eq!(
        serde_json::from_value::<RealtimeEvent>(event_set_wire).unwrap(),
        event_set
    );
    let event_clear = RealtimeEvent::TunFailureAlert(None);
    let event_clear_wire = serde_json::to_value(&event_clear).unwrap();
    assert_eq!(
        serde_json::from_value::<RealtimeEvent>(event_clear_wire).unwrap(),
        event_clear
    );

    let dismiss_cmd = crate::domain::AppCommand::DismissTunFailureAlert;
    let dismiss_wire = serde_json::to_value(&dismiss_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommand>(dismiss_wire).unwrap(),
        dismiss_cmd
    );

    assert_eq!(
        serde_json::from_value::<crate::domain::TunFailureReason>(json!("future_tun_reason"))
            .unwrap(),
        crate::domain::TunFailureReason::Unknown
    );
}

#[test]
fn initial_snapshot_and_network_test_commands_remain_additive_in_v12() {
    let legacy_snapshot = json!({
        "capabilities": [],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert!(decoded_legacy.network_test_sites.is_empty());
    assert_eq!(
        decoded_legacy.ip_provider_settings,
        crate::domain::IpProviderSettings::default()
    );
    assert_eq!(
        decoded_legacy.application_settings.settings.mitm_ui_prefs,
        crate::domain::MitmUiPrefs::default()
    );

    assert_eq!(
        decoded_legacy
            .application_settings
            .settings
            .node_pool_columns,
        crate::domain::NodePoolColumnVisibility::default()
    );

    let site = crate::domain::NetworkTestSite {
        id: "custom-1".into(),
        name: "Claude".into(),
        url: "https://claude.ai".into(),
        custom: true,
    };
    let provider = crate::domain::IpProviderSettings {
        active: crate::domain::IpProviderKind::Cloudflare,
        custom: crate::domain::CustomIpProviderConfig::default(),
    };
    let add_cmd = crate::domain::NetworkTestCommand::AddCustomSite {
        name: site.name.clone(),
        url: site.url.clone(),
    };
    let add_wire = serde_json::to_value(&add_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::NetworkTestCommand>(add_wire).unwrap(),
        add_cmd
    );
    let update_cmd = crate::domain::NetworkTestCommand::UpdateIpProvider {
        settings: Box::new(provider),
    };
    let update_wire = serde_json::to_value(&update_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::NetworkTestCommand>(update_wire).unwrap(),
        update_cmd
    );
    let out = crate::domain::NetworkTestCommandOutput::CustomSiteAdded {
        added: site.clone(),
        custom_sites: vec![site],
    };
    let out_wire = serde_json::to_value(&out).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::NetworkTestCommandOutput>(out_wire).unwrap(),
        out
    );
}

#[test]
fn node_delay_command_output_and_realtime_event_wire_round_trip() {
    let cmd = crate::domain::AppCommand::TestNodeDelay {
        node_refs: vec![
            "manual:nd_us".into(),
            "sub:airport:Tokyo-SS".into(),
            "provider:airport:hk:HK-01".into(),
        ],
        url: "https://www.gstatic.com/generate_204".into(),
        timeout_ms: 5_000,
    };
    let cmd_wire = serde_json::to_value(&cmd).unwrap();
    assert_eq!(cmd_wire["type"], json!("test_node_delay"));
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommand>(cmd_wire).unwrap(),
        cmd
    );

    let out = crate::domain::AppCommandOutput::NodeDelayStarted {
        requested: 3,
        summary: "Started delay test for 3 node(s)".into(),
    };
    let out_wire = serde_json::to_value(&out).unwrap();
    assert_eq!(out_wire["type"], json!("node_delay_started"));
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommandOutput>(out_wire).unwrap(),
        out
    );

    let event = crate::domain::RealtimeEvent::NodeDelayCompleted {
        items: vec![
            crate::domain::NodeDelayCompletedItem {
                node_ref: "manual:nd_us".into(),
                delay_ms: Some(42),
                error: None,
            },
            crate::domain::NodeDelayCompletedItem {
                node_ref: "sub:airport:Tokyo-SS".into(),
                delay_ms: None,
                error: Some(crate::domain::AppError::new(
                    ErrorCode::RequestTimeout,
                    "timed out",
                )),
            },
        ],
    };
    let mut bytes = Vec::new();
    frame::write_message(
        &mut bytes,
        &ClientMessage::RealtimeBatch(vec![event.clone()]),
    )
    .unwrap();
    let ClientMessage::RealtimeBatch(decoded_events) =
        frame::read_message(&mut bytes.as_slice()).unwrap()
    else {
        panic!("expected realtime event message");
    };
    assert_eq!(decoded_events, vec![event]);

    let forward_item: crate::domain::NodeDelayCompletedItem = serde_json::from_value(json!({
        "node_ref": "provider:airport:hk:HK-01",
        "delay_ms": 18,
        "error": null,
        "future_extra_metric": 99
    }))
    .unwrap();
    assert_eq!(forward_item.node_ref, "provider:airport:hk:HK-01");
    assert_eq!(forward_item.delay_ms, Some(18));
    assert!(forward_item.error.is_none());
}

#[test]
fn desktop_capabilities_and_global_hotkey_status_are_additive_on_wire() {
    let legacy_snapshot = json!({
        "capabilities": [],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert!(decoded_legacy.desktop_capabilities.system_proxy_supported);
    assert_eq!(
        decoded_legacy.desktop_capabilities.desktop_kind,
        crate::domain::DesktopEnvironmentKind::Native
    );
    assert_eq!(
        decoded_legacy.global_hotkey_status.state,
        crate::domain::GlobalHotkeyState::Disabled
    );

    let caps = crate::domain::DesktopCapabilities {
        system_proxy_supported: false,
        desktop_kind: crate::domain::DesktopEnvironmentKind::Unknown,
        detected_desktop: Some("Hyprland".into()),
        global_hotkey_uses_portal: true,
    };
    let hotkey = crate::domain::GlobalHotkeyStatus {
        backend: crate::domain::GlobalHotkeyBackendKind::WaylandPortal,
        state: crate::domain::GlobalHotkeyState::PermissionDenied,
        active_trigger: None,
        detail: None,
    };
    let snapshot_wire = json!({
        "capabilities": [],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null,
        "desktop_capabilities": caps,
        "global_hotkey_status": hotkey,
    });
    let decoded_new: InitialSnapshot = serde_json::from_value(snapshot_wire).unwrap();
    assert_eq!(decoded_new.desktop_capabilities, caps);
    assert_eq!(decoded_new.global_hotkey_status, hotkey);

    let event = RealtimeEvent::GlobalHotkeyStatus(hotkey);
    let event_wire = serde_json::to_value(&event).unwrap();
    assert_eq!(
        serde_json::from_value::<RealtimeEvent>(event_wire).unwrap(),
        event
    );
}

#[test]
fn generation_13_network_events_hello_and_event_wire_compatibility() {
    // 1. Legacy v13 Hello JSON omitting `network_events` defaults it to false.
    let legacy_hello: DaemonMessage = serde_json::from_value(json!({
        "Hello": {
            "protocol_version": PROTOCOL_VERSION,
            "app_version": "0.1.0",
            "maintenance": false,
            "channel": "stable",
            "agent": false,
            "hotkey_events": true
        }
    }))
    .unwrap();
    assert!(matches!(
        legacy_hello,
        DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            hotkey_events: true,
            network_events: false,
            ..
        }
    ));

    // 2. New Hello JSON with `network_events: true` deserializes cleanly into a legacy v13 reader
    // that does not know about `network_events`.
    #[derive(serde::Deserialize)]
    enum LegacyDaemonMessageV13 {
        Hello {
            protocol_version: u32,
            app_version: String,
            maintenance: bool,
            channel: String,
            #[serde(default)]
            agent: bool,
            #[serde(default)]
            hotkey_events: bool,
        },
    }
    let new_hello = DaemonMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        app_version: "0.2.0".into(),
        maintenance: false,
        channel: "stable".into(),
        agent: false,
        hotkey_events: true,
        network_events: true,
    };
    let wire = serde_json::to_value(&new_hello).unwrap();
    assert_eq!(wire["Hello"]["network_events"], json!(true));
    let decoded_by_legacy: LegacyDaemonMessageV13 = serde_json::from_value(wire).unwrap();
    assert!(matches!(
        decoded_by_legacy,
        LegacyDaemonMessageV13::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version,
            maintenance: false,
            channel,
            agent: false,
            hotkey_events: true,
        } if app_version == "0.2.0" && channel == "stable"
    ));

    // 3. RealtimeEvent::NetworkChanged wire shape is `{"type":"network_changed"}`.
    let event = RealtimeEvent::NetworkChanged;
    let event_wire = serde_json::to_value(&event).unwrap();
    assert_eq!(event_wire, json!({ "type": "network_changed" }));
    assert_eq!(
        serde_json::from_value::<RealtimeEvent>(event_wire).unwrap(),
        event
    );
}

#[test]
fn startup_config_quarantine_notice_remains_additive_in_v13() {
    let legacy_snapshot = json!({
        "capabilities": [],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    });
    let decoded_legacy: InitialSnapshot = serde_json::from_value(legacy_snapshot).unwrap();
    assert_eq!(decoded_legacy.startup_config_quarantine, None);

    let notice = crate::domain::StartupConfigQuarantineNotice {
        backup_dir: "/tmp/verge/backups/incompatible-20261230-120000".into(),
        files: vec![
            "profiles/profiles.json".into(),
            "profiles/nodes.json".into(),
        ],
    };
    let newer_snapshot = json!({
        "capabilities": [],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null,
        "startup_config_quarantine": notice
    });
    let decoded_newer: InitialSnapshot = serde_json::from_value(newer_snapshot).unwrap();
    assert_eq!(
        decoded_newer.startup_config_quarantine.as_ref(),
        Some(&notice)
    );

    let dismiss_cmd = crate::domain::AppCommand::DismissStartupConfigQuarantine;
    let dismiss_wire = serde_json::to_value(&dismiss_cmd).unwrap();
    assert_eq!(
        serde_json::from_value::<crate::domain::AppCommand>(dismiss_wire).unwrap(),
        dismiss_cmd
    );
}

#[test]
fn effective_dns_inspection_is_additive_and_capability_gated_in_v13() {
    use crate::domain::{
        AppCommand, AppCommandOutput, DnsPolicyEntry, DnsSourceLayer, DnsSourcedEntry,
        EffectiveDnsSnapshot, FakeIpFilterMode, ProfileId,
    };

    // 1. Legacy v13 snapshots omit `dns_inspect_v1` in capabilities.
    let legacy_snapshot: InitialSnapshot = serde_json::from_value(json!({
        "capabilities": [TAP_MITM_V1, TUN_RECOVERY_V1],
        "profiles": [],
        "selected_profile": null,
        "application_settings": {
            "settings": {},
            "data_directory": "/tmp/verge"
        },
        "runtime_settings": null
    }))
    .unwrap();
    assert!(
        !legacy_snapshot
            .capabilities
            .iter()
            .any(|c| c == DNS_INSPECT_V1)
    );

    // 2. InspectEffectiveDns command round-trips cleanly on the wire.
    let cmd = AppCommand::InspectEffectiveDns;
    let cmd_wire = serde_json::to_value(&cmd).unwrap();
    assert_eq!(serde_json::from_value::<AppCommand>(cmd_wire).unwrap(), cmd);

    // 3. Minimal EffectiveDnsSnapshot JSON deserializes with safe defaults for optional fields.
    let minimal: EffectiveDnsSnapshot = serde_json::from_value(json!({})).unwrap();
    assert!(!minimal.dns_enabled);
    assert_eq!(minimal.effective_source, DnsSourceLayer::Default);
    assert_eq!(minimal.fake_ip_filter_mode, FakeIpFilterMode::Blacklist);

    // 4. Populated AppCommandOutput::EffectiveDns round-trips losslessly.
    let populated = EffectiveDnsSnapshot {
        profile_id: Some(ProfileId::parse("daily").unwrap()),
        profile_name: Some("Daily".into()),
        dns_override_active: true,
        dns_enabled: true,
        dns_enabled_source: DnsSourceLayer::GlobalDnsOverride,
        effective_source: DnsSourceLayer::GlobalDnsOverride,
        enhanced_mode: Some("fake-ip".into()),
        enhanced_mode_source: DnsSourceLayer::GlobalDnsOverride,
        fake_ip_range: Some("198.18.0.1/16".into()),
        fake_ip_range_source: DnsSourceLayer::GlobalDnsOverride,
        fake_ip_filter_mode: FakeIpFilterMode::Blacklist,
        fake_ip_filter_mode_source: DnsSourceLayer::Default,
        nameserver: vec![DnsSourcedEntry {
            value: "223.5.5.5".into(),
            source: DnsSourceLayer::GlobalDnsOverride,
        }],
        nameserver_policy: vec![DnsPolicyEntry {
            pattern: "+.ts.net".into(),
            servers: vec!["tailscale://Verge-Tailscale".into()],
            source: DnsSourceLayer::TailscaleMagicDns,
        }],
        fake_ip_filter: vec![DnsSourcedEntry {
            value: "*.lan".into(),
            source: DnsSourceLayer::GlobalDnsOverride,
        }],
        effective_yaml: "enable: true\n".into(),
        credentials_redacted: false,
        ..Default::default()
    };
    let output = AppCommandOutput::EffectiveDns(Box::new(populated));
    let wire = serde_json::to_value(&output).unwrap();
    assert_eq!(
        serde_json::from_value::<AppCommandOutput>(wire).unwrap(),
        output
    );
}
