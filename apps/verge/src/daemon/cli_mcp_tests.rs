use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use serde_json::Value;

use super::*;
use crate::cli::{CliCommand, CliInvocation, client::DaemonClient, execute_invocation};
use crate::domain::{
    AppCommand, AppCommandOutput, CommandActor, CommandApproval, CommandContext, ErrorCode,
    McpAccessMode, McpSettings, NetworkSettings, ProfileId, ProfileSource, UpdatePolicy,
};
use crate::ipc::{
    ClientMessage, DaemonMessage, IpcServer, IpcServerEvent, IpcStream, PROTOCOL_VERSION, frame,
    protocol::CLI_MCP_V1,
};
use crate::ui::{UiRequest, UiRequestEnvelope, UiResponse};

fn unique_sock(tag: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    super::tests::temp_socket_dir().join(format!("vmcp-{tag}-{}-{seq}.sock", std::process::id()))
}

fn pick_free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn seed_profile(backend: &mut Backend) -> ProfileId {
    let id = ProfileId::parse("demo").unwrap();
    let yaml = "\
mixed-port: 7897
mode: rule
proxies:
  - name: HK-01
    type: trojan
    server: hk.example.net
    port: 443
    password: super-secret-proxy-password
  - name: JP-01
    type: vless
    server: jp.example.net
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
proxy-providers:
  sub:
    type: http
    url: https://user:pass@provider.example.com/sub?token=secret-sub-token
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - HK-01
      - JP-01
rules:
  - DOMAIN-SUFFIX,example.com,PROXY
  - MATCH,DIRECT
";
    let profile = crate::domain::Profile::new(
        id.clone(),
        "Demo",
        ProfileSource::Local,
        UpdatePolicy::Manual,
        1_700_000_000,
        None,
    )
    .unwrap();
    backend.profiles.import(profile, yaml).unwrap();
    backend.profiles.select(&id).unwrap();
    let _ = backend.profiles.materialize_runtime(
        &id,
        backend.config.controller,
        &backend.config.secret,
    );
    id
}

#[test]
fn agent_connection_coexists_with_primary_gui_and_blocks_high_risk_commands() {
    let (mut backend, dir) = super::tests::test_backend("agent-auth");
    let current_channel = crate::identity::AppChannel::current();
    backend.config.channel = current_channel;
    let _id = seed_profile(&mut backend);
    backend
        .profiles
        .set_merge_yaml("prepend-rules:\n  - DOMAIN,keep-me.example.com,DIRECT\n")
        .unwrap();
    backend.runtime_error = Some(AppError::new(
        ErrorCode::CoreRejectedConfig,
        "simulated mihomo startup rejection",
    ));
    let secret_marker = backend.config.secret.clone();
    backend.log_app(
        "warning",
        format!("diag with secret={secret_marker} Authorization: Bearer top-secret-token"),
    );

    let socket = unique_sock("auth");
    let (server, incoming) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();

    // Connect a primary GUI client first.
    let mut gui_stream = IpcStream::connect(&socket).unwrap();
    gui_stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    frame::write_message(
        &mut gui_stream,
        &DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version: "test".into(),
            maintenance: false,
            channel: current_channel.id().into(),
            agent: false,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let IpcServerEvent::Connected {
        conn_id: gui_conn,
        protocol_version,
        maintenance,
        channel,
        agent,
        ..
    } = incoming.recv_timeout(Duration::from_secs(3)).unwrap()
    else {
        panic!("expected GUI hello");
    };
    assert!(!agent);
    handle_daemon_connected(
        &server,
        &mut backend,
        gui_conn,
        protocol_version,
        maintenance,
        &channel,
        agent,
    );
    let gui_welcome: ClientMessage = frame::read_message(&mut gui_stream).unwrap();
    assert!(matches!(gui_welcome, ClientMessage::Welcome { .. }));
    assert_eq!(server.primary(), Some(gui_conn));

    // Spawn daemon loop for agent connection requests.
    let stop = Arc::new(AtomicBool::new(false));
    let stop_loop = stop.clone();
    let server_loop = server.clone();
    let handle = thread::spawn(move || {
        let mut buses: HashMap<u64, CommandBus> = HashMap::new();
        let (tx, _rx) = mpsc::channel();
        let mut isolated_jobs = 0usize;
        while !stop_loop.load(Ordering::Acquire) {
            match incoming.recv_timeout(Duration::from_millis(50)) {
                Ok(IpcServerEvent::Connected {
                    conn_id,
                    protocol_version,
                    maintenance,
                    channel,
                    agent,
                    ..
                }) => {
                    handle_daemon_connected(
                        &server_loop,
                        &mut backend,
                        conn_id,
                        protocol_version,
                        maintenance,
                        &channel,
                        agent,
                    );
                }
                Ok(IpcServerEvent::Request { conn_id, envelope }) => {
                    handle_daemon_request(
                        &mut backend,
                        &server_loop,
                        buses.entry(conn_id).or_default(),
                        &tx,
                        conn_id,
                        *envelope,
                        &mut isolated_jobs,
                    );
                }
                Ok(IpcServerEvent::Disconnected { conn_id }) => {
                    server_loop.close(conn_id);
                    buses.remove(&conn_id);
                    backend.optimization_connections.remove(&conn_id);
                    backend.agent_connections.remove(&conn_id);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        backend
    });

    // Agent connects cleanly without displacing primary GUI.
    let mut agent = DaemonClient::connect(&socket).unwrap();
    assert!(
        agent
            .initial()
            .capabilities
            .iter()
            .any(|cap| cap == CLI_MCP_V1)
    );
    assert_eq!(server.primary(), Some(gui_conn));

    // Recent logs redact daemon secret.
    let logs_res = agent
        .profile_read(AppCommand::GetRecentLogs {
            level: Some("warning".into()),
            limit: 10,
        })
        .unwrap();
    let AppCommandOutput::RecentLogs(logs) = logs_res.output else {
        panic!("expected recent logs");
    };
    assert!(logs.iter().any(|entry| {
        entry.payload.contains("[REDACTED_SECRET]")
            && entry.payload.contains("[REDACTED]")
            && !entry.payload.contains(&secret_marker)
            && !entry.payload.contains("top-secret-token")
    }));

    // High-risk commands must be rejected even if a rogue client spoofs UserInterface + Destructive approval.
    let forbidden_requests = vec![
        UiRequest::Profile(AppCommand::InstallHelper),
        UiRequest::Profile(AppCommand::UninstallHelper),
        UiRequest::Profile(AppCommand::QuitApplication),
        UiRequest::Profile(AppCommand::DeleteProfile {
            id: ProfileId::parse("demo").unwrap(),
        }),
        UiRequest::Profile(AppCommand::GetMergedProfileYaml {
            id: ProfileId::parse("demo").unwrap(),
        }),
        UiRequest::Profile(AppCommand::PreviewMergeConfig {
            id: ProfileId::parse("demo").unwrap(),
            yaml: String::new(),
        }),
        UiRequest::Profile(AppCommand::UpdateMergeConfig {
            yaml: "mixed-port: 9999\n".into(),
        }),
        UiRequest::Profile(AppCommand::UpdateMergeConfig {
            yaml: "dns:\n  enable: true\n".into(),
        }),
        UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { enabled: true }),
        UiRequest::Runtime(RuntimeCommand::SetNetworkSettings {
            settings: NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            },
        }),
        UiRequest::Optimization(crate::optimization::Command::Configure { observe: true }),
    ];

    let mut raw_agent = IpcStream::connect(&socket).unwrap();
    // The welcome snapshot queries system settings, including macOS login items.
    // Match DaemonClient's 15s budget here, then restore the command deadline.
    raw_agent
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    frame::write_message(
        &mut raw_agent,
        &DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version: "rogue".into(),
            maintenance: false,
            channel: current_channel.id().into(),
            agent: true,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let welcome: ClientMessage = frame::read_message(&mut raw_agent).unwrap();
    assert!(matches!(welcome, ClientMessage::Welcome { .. }));
    raw_agent
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();

    for (idx, req) in forbidden_requests.into_iter().enumerate() {
        frame::write_message(
            &mut raw_agent,
            &DaemonMessage::Request(Box::new(UiRequestEnvelope {
                request_id: (idx + 1) as u64,
                operation_id: (idx + 1) as u64,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: CommandActor::UserInterface,
                    approval: Some(CommandApproval {
                        max_risk: crate::domain::CommandRisk::Destructive,
                    }),
                },
                request: req,
            })),
        )
        .unwrap();
        let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
            panic!("expected response");
        };
        let err = match env.response {
            UiResponse::Profile { result: Err(e), .. }
            | UiResponse::Runtime { result: Err(e), .. }
            | UiResponse::SystemProxy { result: Err(e), .. }
            | UiResponse::Optimization { result: Err(e), .. } => e,
            other => panic!("expected PermissionDenied error, got {other:?}"),
        };
        assert_eq!(err.code, ErrorCode::PermissionDenied);
    }

    // Controlled write without approval grant on agent connection must also be rejected by CommandBus.
    frame::write_message(
        &mut raw_agent,
        &DaemonMessage::Request(Box::new(UiRequestEnvelope {
            request_id: 99,
            operation_id: 99,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Profile(AppCommand::UpdateMergeConfig {
                yaml: "tcp-concurrent: true\n".into(),
            }),
        })),
    )
    .unwrap();
    let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
        panic!("expected response");
    };
    assert!(matches!(
        env.response,
        UiResponse::Profile { result: Err(ref e), .. } if e.code == ErrorCode::PermissionDenied
    ));

    // Invalid Merge payload must be rejected with ValidationFailed without clearing saved rules.
    frame::write_message(
        &mut raw_agent,
        &DaemonMessage::Request(Box::new(UiRequestEnvelope {
            request_id: 100,
            operation_id: 100,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::Agent,
                approval: Some(CommandApproval {
                    max_risk: crate::domain::CommandRisk::LowRiskWrite,
                }),
            },
            request: UiRequest::Profile(AppCommand::UpdateMergeConfig {
                yaml: "rules: 123\n".into(),
            }),
        })),
    )
    .unwrap();
    let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
        panic!("expected response");
    };
    assert!(matches!(
        env.response,
        UiResponse::Profile { result: Err(ref e), .. } if e.code == ErrorCode::ValidationFailed
    ));

    // Reserved or restricted Format B top-level Merge keys must be rejected without clearing saved rules.
    for (req_id, yaml, expected_code) in [
        (
            101,
            "external-controller: 127.0.0.1:9999\n",
            ErrorCode::InvalidInput,
        ),
        (102, "mixed-port: 9999\n", ErrorCode::PermissionDenied),
    ] {
        frame::write_message(
            &mut raw_agent,
            &DaemonMessage::Request(Box::new(UiRequestEnvelope {
                request_id: req_id,
                operation_id: req_id,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: CommandActor::Agent,
                    approval: Some(CommandApproval {
                        max_risk: crate::domain::CommandRisk::LowRiskWrite,
                    }),
                },
                request: UiRequest::Profile(AppCommand::UpdateMergeConfig { yaml: yaml.into() }),
            })),
        )
        .unwrap();
        let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
            panic!("expected response");
        };
        assert!(matches!(
            env.response,
            UiResponse::Profile { result: Err(ref e), .. } if e.code == expected_code
        ));
    }
    let saved_merge = agent.profile_read(AppCommand::GetMergeConfig).unwrap();
    let AppCommandOutput::MergeConfigYaml {
        yaml: saved_yaml, ..
    } = saved_merge.output
    else {
        panic!("expected saved merge yaml");
    };
    assert!(saved_yaml.contains("keep-me.example.com"));

    // Valid Format B standard Clash/Mihomo Merge payloads with allowlisted keys pass agent
    // validation (in this no-core-binary test daemon they proceed past the agent guard into
    // offline core validation, which returns CoreUnavailable and rolls back saved rules).
    for (req_id, yaml) in [
        (103, "tcp-concurrent: true\n"),
        (104, "rules:\n  - DOMAIN,example.com,DIRECT\n"),
    ] {
        frame::write_message(
            &mut raw_agent,
            &DaemonMessage::Request(Box::new(UiRequestEnvelope {
                request_id: req_id,
                operation_id: req_id,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: CommandActor::Agent,
                    approval: Some(CommandApproval {
                        max_risk: crate::domain::CommandRisk::LowRiskWrite,
                    }),
                },
                request: UiRequest::Profile(AppCommand::UpdateMergeConfig { yaml: yaml.into() }),
            })),
        )
        .unwrap();
        let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
            panic!("expected response");
        };
        assert!(
            matches!(
                env.response,
                UiResponse::Profile { result: Err(ref e), .. } if e.code == ErrorCode::CoreUnavailable
            ),
            "expected valid Format B merge payload to pass agent validation and reach offline core validation, got {:?}",
            env.response
        );
    }

    // Format B merge preview succeeds end-to-end over the agent IPC channel.
    let mut format_b_preview_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::MergePreview {
                input: crate::cli::MergeInput::Inline("tcp-concurrent: true\n".into()),
            },
        },
        &mut format_b_preview_out,
    )
    .unwrap();
    let format_b_preview_json: Value = serde_json::from_slice(&format_b_preview_out).unwrap();
    assert!(
        format_b_preview_json["changed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "tcp-concurrent")
    );

    // Merge preview diff must only include changed keys and must never expose proxy credentials.
    let mut preview_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::MergePreview {
                input: crate::cli::MergeInput::Inline("tcp-concurrent: true\n".into()),
            },
        },
        &mut preview_out,
    )
    .unwrap();
    let preview_text = String::from_utf8(preview_out).unwrap();
    assert!(!preview_text.contains("super-secret-proxy-password"));
    assert!(!preview_text.contains("11111111-2222-3333-4444-555555555555"));
    assert!(!preview_text.contains("secret-sub-token"));
    let preview_json: Value = serde_json::from_str(&preview_text).unwrap();
    assert!(
        preview_json["changed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "tcp-concurrent")
    );
    assert!(
        !preview_json["changed_keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == "proxies")
    );

    // CLI add-rule --dry-run and doctor via execute_invocation.
    let mut cli_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::AddRule {
                rule: "DOMAIN-SUFFIX,github.com,PROXY".into(),
                dry_run: true,
            },
        },
        &mut cli_out,
    )
    .unwrap();
    let dry_json: Value = serde_json::from_slice(&cli_out).unwrap();
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["rule"], "DOMAIN-SUFFIX,github.com,PROXY");
    assert!(
        dry_json["next_merge_yaml"]
            .as_str()
            .unwrap()
            .contains("DOMAIN-SUFFIX,github.com,PROXY")
    );

    // Dry-run with an unknown target must fail via daemon-side target validation.
    let bad_dry = execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::AddRule {
                rule: "DOMAIN-SUFFIX,github.com,NON_EXISTENT_GROUP".into(),
                dry_run: true,
            },
        },
        &mut Vec::new(),
    );
    assert!(bad_dry.is_err());

    // Status and doctor must succeed even when core startup failed with CoreRejectedConfig.
    let mut status_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::Status,
        },
        &mut status_out,
    )
    .unwrap();
    let status_json: Value = serde_json::from_slice(&status_out).unwrap();
    assert_eq!(status_json["core_running"], false);
    assert!(
        status_json["core_error"]
            .as_str()
            .unwrap()
            .contains("simulated mihomo startup rejection")
    );

    let mut doctor_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::Doctor,
        },
        &mut doctor_out,
    )
    .unwrap();
    let doctor_json: Value = serde_json::from_slice(&doctor_out).unwrap();
    assert_eq!(doctor_json["core_running"], false);
    assert!(doctor_json["static_config_audit"]["severity"].is_string());

    drop(agent);
    drop(raw_agent);
    drop(gui_stream);
    stop.store(true, Ordering::Release);
    let backend = handle.join().unwrap();
    assert!(
        backend
            .profiles
            .validate_agent_merge_update("tcp-concurrent: true\n")
            .is_ok()
    );
    assert!(
        backend
            .profiles
            .validate_agent_merge_update("rules:\n  - DOMAIN,example.com,DIRECT\n")
            .is_ok()
    );
    server.shutdown();
    drop(backend);
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn agent_get_merge_config_redacts_secrets_while_ui_keeps_plaintext() {
    let (mut backend, dir) = super::tests::test_backend("agent-merge-redact");
    let id = seed_profile(&mut backend);
    let secret_merge = r#"prepend-proxies:
  - name: secret-ss
    type: ss
    server: 1.2.3.4
    port: 8388
    cipher: aes-256-gcm
    password: MERGE_AGENT_SECRET_PASS_123
rules:
  - DOMAIN,visible.example.com,DIRECT
"#;
    backend.profiles.set_merge_yaml(secret_merge).unwrap();
    backend
        .profiles
        .set_profile_merge_yaml(&id, secret_merge)
        .unwrap();

    let agent_ctx = CommandContext {
        actor: CommandActor::Agent,
        approval: None,
    };
    let ui_ctx = CommandContext {
        actor: CommandActor::UserInterface,
        approval: None,
    };

    let UiResponse::Profile {
        result:
            Ok(AppCommandResult {
                output:
                    AppCommandOutput::MergeConfigYaml {
                        yaml: agent_global, ..
                    },
                ..
            }),
        ..
    } = backend.execute_with_context(UiRequest::Profile(AppCommand::GetMergeConfig), agent_ctx)
    else {
        panic!("expected agent GetMergeConfig response");
    };
    assert!(!agent_global.contains("MERGE_AGENT_SECRET_PASS_123"));
    assert!(agent_global.contains("[REDACTED]"));
    assert!(agent_global.contains("visible.example.com"));

    let UiResponse::Profile {
        result:
            Ok(AppCommandResult {
                output:
                    AppCommandOutput::ProfileMergeConfigYaml {
                        yaml: agent_profile,
                        ..
                    },
                ..
            }),
        ..
    } = backend.execute_with_context(
        UiRequest::Profile(AppCommand::GetProfileMergeConfig { id: id.clone() }),
        agent_ctx,
    )
    else {
        panic!("expected agent GetProfileMergeConfig response");
    };
    assert!(!agent_profile.contains("MERGE_AGENT_SECRET_PASS_123"));
    assert!(agent_profile.contains("[REDACTED]"));
    assert!(agent_profile.contains("visible.example.com"));

    let UiResponse::Profile {
        result:
            Ok(AppCommandResult {
                output:
                    AppCommandOutput::MergeConfigYaml {
                        yaml: ui_global, ..
                    },
                ..
            }),
        ..
    } = backend.execute_with_context(UiRequest::Profile(AppCommand::GetMergeConfig), ui_ctx)
    else {
        panic!("expected UI GetMergeConfig response");
    };
    assert!(ui_global.contains("MERGE_AGENT_SECRET_PASS_123"));

    drop(backend);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_rejects_mcp_management_commands_on_agent_connections() {
    for command in [
        AppCommand::GetMcpSnapshot,
        AppCommand::UpdateMcpSettings {
            settings: McpSettings::default(),
        },
        AppCommand::RotateMcpStaticToken,
        AppCommand::RevokeMcpClient {
            client_id: "c1".into(),
        },
        AppCommand::ClearMcpAuditLog,
        AppCommand::ResolveMcpAuthRequest {
            request_id: "vrg_req_1".into(),
            approved: true,
            grant_write: true,
        },
    ] {
        assert!(
            !is_agent_allowed(&UiRequest::Profile(command.clone())),
            "agent connections must never be allowed to call {command:?}"
        );
    }
}

#[test]
fn daemon_mcp_commands_validate_ports_rotate_tokens_and_handle_port_conflicts() {
    let (mut backend, dir) = super::tests::test_backend("mcp-daemon-commands");
    let initial = backend.initial_snapshot();
    assert!(
        initial
            .capabilities
            .iter()
            .any(|cap| cap == crate::ipc::protocol::MCP_HTTP_V1)
    );

    let invalid_err = backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: 80,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap_err();
    assert_eq!(invalid_err.code, ErrorCode::InvalidInput);

    // Bind an ephemeral loopback port to simulate a port conflict without crashing daemon.
    let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let occupied_port = occupied.local_addr().unwrap().port();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(event_tx)));

    let conflict_res = backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: occupied_port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let AppCommandOutput::McpSnapshot(conflict_snap) = conflict_res.output else {
        panic!("expected McpSnapshot");
    };
    assert!(!conflict_snap.running);
    assert!(conflict_snap.last_error.is_some());
    let first_token = conflict_snap
        .static_token
        .expect("static token generated on enable");
    assert!(first_token.starts_with("vrg_"));
    assert!(
        backend
            .sensitive_values()
            .iter()
            .any(|secret| secret == &first_token),
        "MCP static token must be included in daemon log redaction secrets"
    );

    // Release port and reconcile -> should bind cleanly.
    drop(occupied);
    let bound_res = backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: occupied_port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let AppCommandOutput::McpSnapshot(bound_snap) = bound_res.output else {
        panic!("expected McpSnapshot");
    };
    assert!(bound_snap.running);
    assert_eq!(
        bound_snap.bound_url.as_deref(),
        Some(format!("http://127.0.0.1:{occupied_port}/mcp").as_str())
    );
    assert!(bound_snap.last_error.is_none());

    // Rotate static token -> must produce a different vrg_ token.
    let rotated_res = backend
        .execute_profile(AppCommand::RotateMcpStaticToken)
        .unwrap();
    let AppCommandOutput::McpSnapshot(rotated_snap) = rotated_res.output else {
        panic!("expected McpSnapshot");
    };
    let second_token = rotated_snap.static_token.expect("rotated token");
    assert_ne!(first_token, second_token);
    assert!(second_token.starts_with("vrg_"));

    // Disable MCP -> gracefully stops server and releases port.
    let stopped_res = backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: false,
                port: occupied_port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let AppCommandOutput::McpSnapshot(stopped_snap) = stopped_res.output else {
        panic!("expected McpSnapshot");
    };
    assert!(!stopped_snap.running);
    assert!(stopped_snap.bound_url.is_none());
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", occupied_port)).is_ok(),
        "port must be released immediately after disabling MCP"
    );

    backend.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_logs_filter_source_before_limit_and_preserve_default_order() {
    use crate::domain::LogSource;
    let (mut backend, dir) = super::tests::test_backend("mcp-log-sources");
    backend.recent_logs.clear();
    backend.log_app("info", "System proxy phase=write, backend=helper");
    backend.push_recent_log(LogEvent {
        source: LogSource::Mihomo,
        level: "warning".into(),
        payload: "core ready".into(),
    });
    let socket = unique_sock("log-src");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    let mut fetch = |source, limit| {
        let (reply, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::Logs {
                source,
                level: None,
                limit,
                reply,
            },
        );
        rx.blocking_recv().unwrap().unwrap()
    };
    let both = fetch(None, 2);
    assert_eq!(both.count, 2);
    assert_eq!(both.logs[0].source, LogSource::App);
    assert_eq!(both.logs[1].source, LogSource::Mihomo);
    assert_eq!(fetch(Some(LogSource::App), 1).logs, both.logs[..1]);
    assert_eq!(fetch(Some(LogSource::Mihomo), 1).logs, both.logs[1..]);
    assert_eq!(fetch(Some(LogSource::Tap), 1).count, 0);
    drop(server);
    let _ = fs::remove_file(socket);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn daemon_mcp_profiles_redacts_subscription_url_and_merge_apply_blocks_sensitive_keys() {
    let (mut backend, dir) = super::tests::test_backend("mcp-daemon-redaction");
    let remote_id = ProfileId::parse("remote_sub").unwrap();
    let secret_url = "https://sub.secret.example/api/v1?token=super_secret_token_999";
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: remote_id.clone(),
            name: "Secret Subscription".into(),
            yaml: "mixed-port: 7897\nproxies:\n  - name: HK\n    type: ss\n    server: 1.2.3.4\n    port: 443\n    cipher: aes-128-gcm\n    password: secret\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies:\n      - HK\nrules:\n  - MATCH,PROXY\n".into(),
            source: ProfileSource::Remote {
                url: secret_url.into(),
            },
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&remote_id).unwrap();

    let socket = unique_sock("mcp-redact");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();

    // 1. verge_profiles must never expose subscription URL or credentials
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::Profiles(tx),
    );
    let profiles_out = rx.blocking_recv().unwrap().unwrap();
    let serialized = serde_json::to_string(&profiles_out).unwrap();
    assert!(!serialized.contains("sub.secret.example"));
    assert!(!serialized.contains("super_secret_token_999"));
    assert_eq!(profiles_out.profiles.len(), 1);
    assert_eq!(profiles_out.profiles[0].source_kind, "remote");
    assert_eq!(profiles_out.profiles[0].rule_count, 1);
    assert_eq!(profiles_out.profiles[0].proxy_group_count, 1);

    // 2. verge_merge_apply must reject sensitive keys like dns / tun / mixed-port
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let static_token = backend
        .mcp
        .snapshot()
        .static_token
        .expect("static token enabled");
    let live_auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&static_token)
        .expect("valid live write auth");
    for forbidden_yaml in [
        "dns:\n  enable: true\n",
        "tun:\n  enable: true\n",
        "mixed-port: 9999\n",
        "global-client-fingerprint: chrome\n",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::MergeApply {
                auth: live_auth.clone(),
                yaml: forbidden_yaml.into(),
                reply: tx,
            },
        );
        let err = rx.blocking_recv().unwrap().unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::PermissionDenied,
            "must reject sensitive merge key in {forbidden_yaml}"
        );
    }

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_sliding_windows_bound_traffic_60s_and_closed_connections_150_and_reset_on_restart() {
    use crate::domain::{Connection, ConnectionSnapshot, TrafficEvent};

    fn make_conn(id: usize, host: &str, chain: &str) -> Connection {
        Connection {
            id: format!("conn-{id}"),
            network: "tcp".into(),
            host: host.into(),
            destination: format!("10.0.0.{}:443", (id % 250) + 1),
            process: "curl".into(),
            upload: 100 + id as u64,
            download: 200 + id as u64,
            start: "2026-12-24T00:00:00Z".into(),
            rule: "DOMAIN-SUFFIX".into(),
            rule_payload: "example.com".into(),
            chains: vec!["PROXY".into(), chain.into()],
            ..Default::default()
        }
    }

    let (mut backend, dir) = super::tests::test_backend("sliding-windows");

    // 1. 60s traffic sliding window: push 75 samples, keep latest 60, track peak and totals.
    for i in 1..=75u64 {
        let up = if i == 5 { 99_999 } else { i * 10 };
        let down = if i == 10 { 222_222 } else { i * 20 };
        backend.record_traffic_sample(TrafficEvent { up, down });
    }
    let snapshot = backend.initial_snapshot();
    assert_eq!(snapshot.traffic_history.len(), super::TRAFFIC_HISTORY_CAP);
    assert_eq!(snapshot.traffic_history.first().unwrap().up, 160);
    assert_eq!(snapshot.traffic_history.last().unwrap().up, 750);
    assert_eq!(snapshot.traffic_peak_up, 99_999);
    assert_eq!(snapshot.traffic_peak_down, 222_222);
    // Totals come strictly from authoritative /connections snapshots, never double-counted with /traffic.
    assert_eq!(snapshot.traffic_total_up, 0);
    assert_eq!(snapshot.traffic_total_down, 0);

    // 2. 150 closed connections sliding window via consecutive snapshot diffs (newest first).
    for batch in 0..160usize {
        let active = vec![make_conn(batch, &format!("h{batch}.example.com"), "HK-01")];
        backend.record_connections_snapshot(&ConnectionSnapshot {
            connection_count: active.len(),
            connections: active,
            download_total: (batch as u64 + 1) * 1_000,
            upload_total: (batch as u64 + 1) * 500,
        });
    }
    // Close the final active connection (159) as well.
    backend.record_connections_snapshot(&ConnectionSnapshot {
        connection_count: 0,
        connections: Vec::new(),
        download_total: 200_000,
        upload_total: 100_000,
    });
    // Additional /traffic samples after /connections must NOT double-add onto cumulative totals.
    backend.record_traffic_sample(TrafficEvent {
        up: 5_000,
        down: 12_000,
    });
    let snapshot = backend.initial_snapshot();
    assert_eq!(snapshot.traffic_total_up, 100_000);
    assert_eq!(snapshot.traffic_total_down, 200_000);
    assert_eq!(
        snapshot.closed_connections.len(),
        super::CLOSED_CONNECTIONS_CAP
    );
    assert_eq!(snapshot.closed_connections[0].connection.id, "conn-159");
    assert!(
        snapshot.closed_connections[0]
            .closed_at
            .is_some_and(|ts| ts > 0)
    );
    assert_eq!(snapshot.closed_connections[149].connection.id, "conn-10");

    // 3. Core restart resets traffic sliding window, peaks, totals, and active baseline while retaining closed history.
    backend.reset_core_telemetry();
    let after_reset = backend.initial_snapshot();
    assert!(after_reset.traffic_history.is_empty());
    assert_eq!(after_reset.traffic_peak_up, 0);
    assert_eq!(after_reset.traffic_peak_down, 0);
    assert_eq!(after_reset.traffic_total_up, 0);
    assert_eq!(after_reset.traffic_total_down, 0);
    assert_eq!(
        after_reset.closed_connections.len(),
        super::CLOSED_CONNECTIONS_CAP
    );

    backend.shutdown();
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mcp_connections_redacts_sensitive_fields_and_enforces_combined_limit() {
    use crate::domain::{ClosedConnectionEntry, Connection, ConnectionSnapshot};

    let make_conn = |id: &str, host: &str, dest: &str, payload: &str, chain: &str| Connection {
        id: id.into(),
        network: "tcp".into(),
        host: host.into(),
        destination: dest.into(),
        upload: 10,
        download: 20,
        start: "2026-12-24T00:00:00Z".into(),
        rule: "DOMAIN".into(),
        rule_payload: payload.into(),
        chains: vec!["PROXY".into(), chain.into()],
        ..Default::default()
    };

    let active = vec![
        make_conn(
            "a1",
            "https://sub.example.com/feed?token=topsecret123&ok=1",
            "alice:hunter2@proxy.example.com:8080",
            "api.example.com/v1?api_key=leak999",
            "/Users/alice/bin/app",
        ),
        make_conn("a2", "b.example.com", "1.1.1.1:443", "ctrl-sec-42", "HK-01"),
        make_conn("a3", "c.example.com", "1.1.1.2:443", "example.com", "HK-01"),
    ];
    let closed: Vec<ClosedConnectionEntry> = (1..=4)
        .map(|i| ClosedConnectionEntry {
            connection: make_conn(
                &format!("c{i}"),
                &format!("closed{i}.example.com/sub?secret=closedsec{i}"),
                "2.2.2.2:443",
                "example.com",
                "JP-01",
            ),
            closed_at: Some(1_700_000_000 + i64::from(i)),
        })
        .collect();
    let sensitive = vec!["/Users/alice".to_owned()];

    // 1) Shared limit: 3 active + 4 closed with limit=5 -> 3 active + 2 closed = 5 total.
    let out = super::mcp::build_mcp_connections_output(
        ConnectionSnapshot {
            upload_total: 100,
            download_total: 200,
            connection_count: active.len(),
            connections: active.clone(),
        },
        closed.clone(),
        None,
        None,
        5,
        true,
        "ctrl-sec-42",
        &sensitive,
    );
    let returned_closed = out.closed_connections.as_ref().unwrap();
    assert_eq!(out.connections.len(), 3);
    assert_eq!(returned_closed.len(), 2);
    assert!(out.connections.len() + returned_closed.len() <= 5);
    assert_eq!(out.matched_connections, 7);

    let serialized = serde_json::to_string(&out).unwrap();
    for secret in [
        "topsecret123",
        "hunter2",
        "leak999",
        "ctrl-sec-42",
        "/Users/alice",
        "closedsec1",
        "closedsec2",
    ] {
        assert!(
            !serialized.contains(secret),
            "MCP connections output leaked sensitive value {secret}: {serialized}"
        );
    }
    assert!(out.connections[0].host.contains("token=[REDACTED]"));
    assert!(out.connections[0].destination.contains("[REDACTED]@"));
    assert!(
        out.connections[0]
            .rule_payload
            .contains("api_key=[REDACTED]")
    );

    // 2) Active fills entire limit (limit=2): closed receives 0 entries so total <= limit.
    let capped = super::mcp::build_mcp_connections_output(
        ConnectionSnapshot {
            upload_total: 100,
            download_total: 200,
            connection_count: active.len(),
            connections: active.clone(),
        },
        closed.clone(),
        None,
        None,
        2,
        true,
        "ctrl-sec-42",
        &sensitive,
    );
    assert_eq!(capped.connections.len(), 2);
    assert_eq!(capped.closed_connections.as_ref().unwrap().len(), 0);
    assert_eq!(capped.matched_connections, 7);

    // An active ID outside the page still suppresses its closed copy.
    let mut overlapping = closed.clone();
    overlapping[0].connection.id.clone_from(&active[2].id);
    let snapshot = ConnectionSnapshot {
        upload_total: 100,
        download_total: 200,
        connection_count: 12,
        connections: active.clone(),
    };
    let deduped = super::mcp::build_mcp_connections_output(
        snapshot.clone(),
        overlapping.clone(),
        Some("  ".into()),
        None,
        2,
        true,
        "ctrl-sec-42",
        &sensitive,
    );
    assert_eq!(deduped.total_connections, 12);
    assert_eq!(deduped.matched_connections, 6);
    assert_eq!(deduped.connections.len(), 2);
    assert!(deduped.closed_connections.unwrap().is_empty());

    let filtered = super::mcp::build_mcp_connections_output(
        snapshot.clone(),
        overlapping,
        None,
        Some("jp-01".into()),
        1,
        true,
        "ctrl-sec-42",
        &sensitive,
    );
    assert_eq!(filtered.matched_connections, 3);
    assert!(filtered.connections.is_empty());
    let page = filtered.closed_connections.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, "c2");

    // Filtering cannot act as an oracle for redacted secret tokens or path segments.
    let chain_oracle = super::mcp::build_mcp_connections_output(
        snapshot,
        Vec::new(),
        None,
        Some("alice".into()),
        1,
        false,
        "ctrl-sec-42",
        &sensitive,
    );
    assert_eq!(chain_oracle.matched_connections, 0);
    assert!(chain_oracle.closed_connections.is_none());

    let oracle = super::mcp::build_mcp_connections_output(
        ConnectionSnapshot {
            upload_total: 100,
            download_total: 200,
            connection_count: active.len(),
            connections: active,
        },
        closed,
        Some("topsecret123".into()),
        None,
        10,
        true,
        "ctrl-sec-42",
        &sensitive,
    );
    assert_eq!(oracle.matched_connections, 0);
    assert!(oracle.connections.is_empty());
    assert!(oracle.closed_connections.as_ref().unwrap().is_empty());
}

#[test]
fn daemon_mcp_v3_system_proxy_dns_yaml_tailscale_app_settings_and_geodata() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v3-core");
    backend.config.helper_socket = unique_sock("mcp-v3-helper");
    seed_profile(&mut backend);
    let socket = unique_sock("mcp-v3-core");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let (event_tx, event_rx) = mpsc::channel();
    let mut tray_state = tray::TrayState::new();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth_rw = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("live write auth");

    // 1. System Proxy: read, incremental add_bypass/remove_bypass, mutual exclusion, high-risk soft confirm, and undo.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetSystemProxy(tx),
    );
    let sp0 = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(sp0.settings.host, "127.0.0.1");
    assert!(sp0.settings.use_default_bypass);
    assert!(
        sp0.settings
            .effective_bypass
            .iter()
            .any(|entry| entry == "localhost")
    );

    // Mutual exclusion: bypass + add_bypass rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateSystemProxy {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateSystemProxyInput {
                bypass: Some(vec!["a.local".into()]),
                add_bypass: Some(vec!["b.local".into()]),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Low-risk incremental add_bypass + guard applies directly and records undo.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateSystemProxy {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateSystemProxyInput {
                add_bypass: Some(vec!["corp.internal".into(), "10.20.0.0/16".into()]),
                guard_enabled: Some(true),
                guard_interval_secs: Some(45),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let sp_added =
        recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx).unwrap();
    assert!(sp_added.applied && !sp_added.needs_confirmation);
    assert!(sp_added.snapshot_id.is_some());
    assert_eq!(
        sp_added.current.settings.bypass,
        vec!["corp.internal".to_owned(), "10.20.0.0/16".to_owned()]
    );
    assert!(sp_added.current.settings.guard_enabled);
    assert_eq!(sp_added.current.settings.guard_interval_secs, 45);

    // Low-risk remove_bypass removes only the requested item.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateSystemProxy {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateSystemProxyInput {
                remove_bypass: Some(vec!["10.20.0.0/16".into()]),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let sp_removed =
        recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx).unwrap();
    assert!(sp_removed.applied);
    assert_eq!(
        sp_removed.current.settings.bypass,
        vec!["corp.internal".to_owned()]
    );

    // High-risk PAC/host/clear-all-bypass/wildcard-all/remove-last-bypass without confirmed=true
    // returns preview without mutating disk.
    for high_risk_input in [
        crate::mcp::backend::McpUpdateSystemProxyInput {
            host: Some("127.0.0.2".into()),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            pac_mode: Some(true),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            bypass: Some(Vec::new()),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            use_default_bypass: Some(false),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            add_bypass: Some(vec!["*".into()]),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            add_bypass: Some(vec!["*.*".into()]),
            ..Default::default()
        },
        crate::mcp::backend::McpUpdateSystemProxyInput {
            remove_bypass: Some(vec!["corp.internal".into()]),
            ..Default::default()
        },
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::UpdateSystemProxy {
                auth: auth_rw.clone(),
                input: high_risk_input,
                reply: tx,
            },
        );
        let preview = rx.blocking_recv().unwrap().unwrap();
        assert!(!preview.applied && preview.needs_confirmation);
        assert_eq!(preview.risk, "high");
        assert!(preview.impact_warning.is_some());
        assert_eq!(backend.settings.get().system_proxy.host, "127.0.0.1");
        assert!(!backend.settings.get().system_proxy.pac_mode);
        assert_eq!(
            backend.settings.get().system_proxy.bypass,
            vec!["corp.internal".to_owned()]
        );
    }

    // High-risk host + pac_mode with confirmed=true applies, and verge_revert_last_change rolls it back.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateSystemProxy {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateSystemProxyInput {
                host: Some("127.0.0.2".into()),
                pac_mode: Some(true),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let sp_confirmed =
        recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx).unwrap();
    assert!(sp_confirmed.applied && !sp_confirmed.needs_confirmation);
    assert_eq!(backend.settings.get().system_proxy.host, "127.0.0.2");
    assert!(backend.settings.get().system_proxy.pac_mode);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted_sp =
        recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx).unwrap();
    assert!(reverted_sp.reverted);
    assert_eq!(reverted_sp.change_kind, "system_proxy");
    assert_eq!(backend.settings.get().system_proxy.host, "127.0.0.1");
    assert!(!backend.settings.get().system_proxy.pac_mode);

    // 2. verge_get_global_layers returns persisted dns_yaml even when dns_override_enabled == false,
    // and redacts embedded credentials/query/non-standard DoH paths while preserving scheme + host.
    let mut core_with_secret = backend.profiles.network_settings().unwrap();
    core_with_secret.dns_override = false;
    core_with_secret.dns_yaml = "\
enable: true
enhanced-mode: fake-ip
nameserver:
  - https://1.1.1.1/dns-query
  - https://user:pass@doh.example.com/dns-query?token=leaked
  - https://dns.nextdns.io/secret-id-42/macbook
  - h3://dns.controld.com/p998877
  - quic://dns.adguard-dns.com:853/private-token
  - tls://user:pw@dot.example.com:853/tenant-path?k=1
"
    .into();
    core_with_secret.external_controller = crate::domain::ExternalControllerSettings {
        enabled: true,
        address: "127.0.0.1:19097".into(),
        secret: "super-secret-ec-token-9999".into(),
    };
    backend.update_core_network(core_with_secret).unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let layers = rx.blocking_recv().unwrap().unwrap();
    assert!(!layers.network_settings.dns_override_enabled);
    assert!(layers.dns_yaml.contains("https://1.1.1.1/dns-query"));
    assert_eq!(layers.dns_yaml, layers.network_settings.dns_yaml);
    assert!(
        layers
            .dns_yaml
            .contains("https://doh.example.com/dns-query?[REDACTED]")
    );
    assert!(
        layers
            .dns_yaml
            .contains("https://dns.nextdns.io/[REDACTED]")
    );
    assert!(layers.dns_yaml.contains("h3://dns.controld.com/[REDACTED]"));
    assert!(
        layers
            .dns_yaml
            .contains("quic://dns.adguard-dns.com:853/[REDACTED]")
    );
    assert!(
        layers
            .dns_yaml
            .contains("tls://dot.example.com:853/[REDACTED]?[REDACTED]")
    );
    assert!(!layers.dns_yaml.contains("token=leaked"));
    assert!(!layers.dns_yaml.contains("user:pass"));
    assert!(!layers.dns_yaml.contains("secret-id-42"));
    assert!(!layers.dns_yaml.contains("p998877"));
    assert!(!layers.dns_yaml.contains("private-token"));
    assert!(!layers.dns_yaml.contains("tenant-path"));

    // 3. verge_status & verge_get_app_settings return helper_status & redacted external_controller (NEVER plaintext secret!).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::Status(tx),
    );
    let status = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(status.data_directory, dir.display().to_string());
    assert_eq!(
        status.helper_status,
        crate::mcp::backend::McpHelperStatus::NotInstalled
    );
    assert!(status.external_controller.enabled);
    assert_eq!(status.external_controller.address, "127.0.0.1:19097");
    assert!(status.external_controller.has_secret);
    let status_json = serde_json::to_string(&status).unwrap();
    assert!(!status_json.contains("super-secret-ec-token-9999"));

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetAppSettings(tx),
    );
    let app_settings = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(
        app_settings.helper_status,
        crate::mcp::backend::McpHelperStatus::NotInstalled
    );
    assert!(app_settings.external_controller.enabled);
    assert!(app_settings.external_controller.has_secret);
    let app_settings_json = serde_json::to_string(&app_settings).unwrap();
    assert!(!app_settings_json.contains("super-secret-ec-token-9999"));

    // 4. Tailscale: disabled state returns persisted settings + `subnets` (never `dns_domains`);
    // exit_node / enabled require confirmation; low-risk updates apply directly; undo reverts.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateTailscaleSettings {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateTailscaleSettingsInput {
                hostname: Some("office-mac".into()),
                subnets: Some(vec!["10.10.0.0/16".into()]),
                magic_dns: Some(false),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let ts_low = rx.blocking_recv().unwrap().unwrap();
    assert!(ts_low.applied && !ts_low.needs_confirmation);
    assert_eq!(ts_low.settings.hostname, "office-mac");
    assert_eq!(ts_low.settings.subnets, vec!["10.10.0.0/16".to_owned()]);
    assert!(!ts_low.settings.magic_dns);

    // Read verge_tailscale_status while disabled -> still returns saved settings & `subnets`!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TailscaleStatus(tx),
    );
    let ts_status = rx.blocking_recv().unwrap().unwrap();
    assert!(!ts_status.enabled);
    assert_eq!(ts_status.state, "disabled");
    assert_eq!(ts_status.hostname.as_deref(), Some("office-mac"));
    assert_eq!(ts_status.subnets, vec!["10.10.0.0/16".to_owned()]);
    assert_eq!(ts_status.settings.hostname, "office-mac");
    assert_eq!(ts_status.settings.subnets, vec!["10.10.0.0/16".to_owned()]);
    assert!(!ts_status.settings.magic_dns);
    let ts_status_json = serde_json::to_string(&ts_status).unwrap();
    assert!(!ts_status_json.contains("dns_domains"));

    // High-risk exit_node / enabled toggle without confirmed=true returns preview.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateTailscaleSettings {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateTailscaleSettingsInput {
                enabled: Some(true),
                exit_node: Some("100.64.1.1".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let ts_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!ts_preview.applied && ts_preview.needs_confirmation);
    assert!(
        ts_preview
            .impact_warning
            .as_deref()
            .is_some_and(|w| w.contains("浏览器"))
    );
    assert!(
        !backend
            .profiles
            .network_settings()
            .unwrap()
            .tailscale
            .enabled
    );

    // Confirm exit_node update, then revert via verge_revert_last_change.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateTailscaleSettings {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateTailscaleSettingsInput {
                exit_node: Some("100.64.1.1".into()),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let ts_confirmed = rx.blocking_recv().unwrap().unwrap();
    assert!(ts_confirmed.applied);
    assert_eq!(
        ts_confirmed.settings.exit_node.as_deref(),
        Some("100.64.1.1")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted_ts = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted_ts.reverted);
    assert_eq!(reverted_ts.change_kind, "tailscale_settings");
    assert!(
        backend
            .profiles
            .network_settings()
            .unwrap()
            .tailscale
            .exit_node
            .is_none()
    );

    // 5. App settings: update safe preferences + TailRemote targets + undo; reject invalid target.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateAppSettings {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateAppSettingsInput {
                tailremote_targets: Some(vec![crate::mcp::backend::McpTailRemoteTarget {
                    id: "bad".into(),
                    name: "Bad".into(),
                    address: "http://127.0.0.1:7443".into(),
                }]),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateAppSettings {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateAppSettingsInput {
                theme: Some("dark".into()),
                language: Some("zh-CN".into()),
                log_limit: Some(1200),
                global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
                tailremote_targets: Some(vec![crate::mcp::backend::McpTailRemoteTarget {
                    id: "home-mac".into(),
                    name: "Home Mac".into(),
                    address: "mac.home.ts.net".into(),
                }]),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let app_updated = rx.blocking_recv().unwrap().unwrap();
    assert!(app_updated.applied);
    assert_eq!(app_updated.current.theme, "dark");
    assert_eq!(app_updated.current.language, "zh-CN");
    assert_eq!(app_updated.current.log_limit, 1200);
    assert_eq!(
        app_updated.current.global_hotkey.as_deref(),
        Some("CmdOrCtrl+Shift+V")
    );
    assert_eq!(
        app_updated.current.tailremote_targets[0].address,
        "https://mac.home.ts.net:7443/"
    );
    assert!(!backend.settings.get().launch_at_login);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted_app = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted_app.reverted);
    assert_eq!(reverted_app.change_kind, "app_settings");
    assert_eq!(
        backend.settings.get().theme,
        crate::domain::ThemePreference::System
    );
    assert_eq!(backend.settings.get().log_limit, 500);
    assert!(backend.settings.get().global_hotkey.is_none());
    assert!(backend.settings.get().tailremote_targets.is_empty());

    // 6. GeoData: unconfirmed returns preview; invalid kind rejected; revoked auth on commit cleans candidate.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateGeoData {
            auth: auth_rw.clone(),
            kind: "geosite".into(),
            confirmed: false,
            reply: tx,
        },
    );
    let geo_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!geo_preview.updated && geo_preview.needs_confirmation);
    assert_eq!(geo_preview.kind, "geosite");
    assert!(geo_preview.impact_warning.is_some());

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateGeoData {
            auth: auth_rw.clone(),
            kind: "invalid".into(),
            confirmed: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Simulate ApplyGeoData commit after mode downgraded to ReadOnly -> MUST reject & delete staged file.
    let staged_geo = dir.join("fake-geoip.dat");
    fs::write(&staged_geo, b"test-geo").unwrap();
    backend.geo_job_running = true;
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::ApplyGeoData {
            auth: auth_rw,
            kind: crate::domain::GeoDataKind::GeoIp,
            kind_label: "geoip",
            asset: "geoip.dat".into(),
            result: Ok((staged_geo.clone(), "deadbeef".into())),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(!backend.geo_job_running);
    assert!(!staged_geo.exists());

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
#[cfg(unix)]
fn daemon_mcp_v3_automation_scenes_failover_revert_and_http_e2e_guards() {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::net::UnixListener;

    let dir = PathBuf::from(format!("/tmp/vmcp-v3-auto-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let config = BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        binary: dir.join("missing-mihomo"),
        manifest: dir.join("missing-manifest.json"),
        controller: available_controller().unwrap(),
        secret: generate_secret().unwrap(),
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.join("recovery.json"),
        helper_socket: dir.join("helper.sock"),
        data_dir: dir.clone(),
    };
    let mut backend = Backend::new(config).unwrap();
    let profile_id = seed_profile(&mut backend);
    // Seed a failover event into optimization.json and reload optimization service so
    // verge_revert_failover can revert it end-to-end against a local mock Mihomo Unix socket!
    let paths = crate::config::DataPaths::new(&dir);
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::create_dir_all(paths.runtime_dir()).unwrap();
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let auto_json = serde_json::json!({
        "version": 1,
        "observe_enabled": false,
        "active_probes_enabled": true,
        "failover_policy": {
            "enabled": false,
            "target_groups": [],
            "failure_threshold": 2,
            "cooldown_secs": 300
        },
        "network_scenes": []
    });
    let hist_json = serde_json::json!({
        "version": 1,
        "reports": [],
        "failover_history": [{
            "id": "fo-evt-1",
            "timestamp": now_ts,
            "group": "PROXY",
            "previous": "HK-01",
            "selected": "JP-01",
            "reason": "dual probe timeout",
            "profile_id": profile_id.as_str(),
            "reverted": false
        }]
    });
    fs::write(
        paths.automation_file(),
        serde_json::to_vec(&auto_json).unwrap(),
    )
    .unwrap();
    fs::write(
        paths.doctor_history_file(),
        serde_json::to_vec(&hist_json).unwrap(),
    )
    .unwrap();
    backend.optimization = crate::optimization::Service::new(dir.clone());

    // Start a tiny mock Mihomo HTTP-over-Unix-socket server at control/mihomo.sock.
    let ctrl_sock = backend.config.internal_socket();
    let _ = fs::remove_file(&ctrl_sock);
    let listener = UnixListener::bind(&ctrl_sock).unwrap();
    listener.set_nonblocking(true).unwrap();
    let selected_node = Arc::new(std::sync::Mutex::new("JP-01".to_owned()));
    let stop_mock = Arc::new(AtomicBool::new(false));
    let mock_selected = selected_node.clone();
    let mock_stop = stop_mock.clone();
    let mock_thread = thread::spawn(move || {
        while !mock_stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(1)))
                        .unwrap();
                    // The controller can send the request line, headers and body in separate writes.
                    let mut reader = BufReader::new(&stream);
                    let mut req = String::new();
                    reader.read_line(&mut req).unwrap();
                    let mut length = 0;
                    for line in reader.by_ref().lines() {
                        let line = line.unwrap();
                        if line.is_empty() {
                            break;
                        }
                        if let Some(value) = line.strip_prefix("Content-Length:") {
                            length = value.trim().parse::<usize>().unwrap();
                        }
                    }
                    if req.starts_with("PUT /proxies/PROXY") {
                        let mut body = vec![0; length];
                        reader.read_exact(&mut body).unwrap();
                        let value: Value = serde_json::from_slice(&body).unwrap();
                        *mock_selected.lock().unwrap() = value["name"].as_str().unwrap().to_owned();
                        let _ = stream.write_all(
                            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    } else if req.starts_with("GET /proxies") {
                        let cur = mock_selected.lock().unwrap().clone();
                        let payload = serde_json::json!({
                            "proxies": {
                                "PROXY": {
                                    "type": "Selector",
                                    "now": cur,
                                    "all": ["HK-01", "JP-01"]
                                },
                                "HK-01": { "type": "Shadowsocks", "history": [] },
                                "JP-01": { "type": "Shadowsocks", "history": [] }
                            }
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let socket = unique_sock("mcp-v3-auto");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let (event_tx, event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");

    // Run a lightweight daemon event pump so real HTTP requests flow through McpServerHandle -> DaemonMcpBackend -> Backend!
    let stop_pump = Arc::new(AtomicBool::new(false));
    let pump_stop = stop_pump.clone();
    let pump_server = server.clone();
    let pump_thread = thread::spawn(move || {
        let mut tray_state = tray::TrayState::new();
        while !pump_stop.load(Ordering::Relaxed) {
            match event_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(DaemonEvent::McpTask(task)) => {
                    super::mcp::handle_task(
                        &mut backend,
                        &pump_server,
                        &mut tray_state,
                        &event_tx,
                        *task,
                    );
                }
                Ok(DaemonEvent::McpCommit(commit)) => {
                    super::mcp::handle_commit(&mut backend, &pump_server, &mut tray_state, *commit);
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        backend
    });

    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let call = |id: u64, name: &str, arguments: Value| -> (u16, Value) {
        let resp = client
            .post(format!("http://127.0.0.1:{port}/mcp"))
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .body(
                serde_json::to_vec(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                }))
                .unwrap(),
            )
            .send()
            .unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        (status, body)
    };

    // 1. verge_get_automation returns seeded failover event & initial policy.
    let (st, auto0) = call(1, "verge_get_automation", serde_json::json!({}));
    assert_eq!(st, 200);
    assert_eq!(auto0["result"]["isError"], false);
    assert_eq!(
        auto0["result"]["structuredContent"]["recent_failover_events"][0]["id"],
        "fo-evt-1"
    );

    // 2. verge_update_automation: adding a scene with action.system_proxy requires confirmed=true!
    let (st, auto_preview) = call(
        20,
        "verge_update_automation",
        serde_json::json!({
            "observe_enabled": true,
            "active_probes_enabled": true,
            "failover_policy": {
                "enabled": true,
                "target_groups": ["PROXY", "AI"],
                "failure_threshold": 3,
                "cooldown_secs": 180
            },
            "upsert_scene": {
                "id": "office-wifi",
                "name": "Office Wi-Fi",
                "enabled": true,
                "matcher": { "kind": "ssid_exact", "value": "Corp-5G" },
                "action": { "mode": "direct", "system_proxy": false }
            }
        }),
    );
    assert_eq!(st, 200);
    assert_eq!(auto_preview["result"]["isError"], false);
    assert_eq!(
        auto_preview["result"]["structuredContent"]["applied"],
        false
    );
    assert_eq!(
        auto_preview["result"]["structuredContent"]["needs_confirmation"],
        true
    );
    assert_eq!(auto_preview["result"]["structuredContent"]["risk"], "high");
    assert!(
        auto_preview["result"]["structuredContent"]["current"]["network_scenes"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Re-calling with confirmed=true applies the multi-group failover policy + upsert_scene.
    let (st, auto1) = call(
        2,
        "verge_update_automation",
        serde_json::json!({
            "observe_enabled": true,
            "active_probes_enabled": true,
            "failover_policy": {
                "enabled": true,
                "target_groups": ["PROXY", "AI"],
                "failure_threshold": 3,
                "cooldown_secs": 180
            },
            "upsert_scene": {
                "id": "office-wifi",
                "name": "Office Wi-Fi",
                "enabled": true,
                "matcher": { "kind": "ssid_exact", "value": "Corp-5G" },
                "action": { "mode": "direct", "system_proxy": false }
            },
            "confirmed": true
        }),
    );
    assert_eq!(st, 200);
    assert_eq!(auto1["result"]["isError"], false);
    assert_eq!(auto1["result"]["structuredContent"]["applied"], true);
    assert_eq!(
        auto1["result"]["structuredContent"]["needs_confirmation"],
        false
    );
    let sc = &auto1["result"]["structuredContent"]["current"];
    assert_eq!(sc["observe_enabled"], true);
    assert_eq!(sc["failover_policy"]["enabled"], true);
    assert_eq!(sc["failover_policy"]["failure_threshold"], 3);
    assert_eq!(sc["failover_policy"]["cooldown_secs"], 180);
    assert_eq!(sc["network_scenes"].as_array().unwrap().len(), 1);
    assert_eq!(sc["network_scenes"][0]["id"], "office-wifi");

    // Modifying an existing scene whose action contains system_proxy also requires confirmed=true,
    // whereas updating an unrelated automation switch applies directly.
    let (st, mod_preview) = call(
        21,
        "verge_update_automation",
        serde_json::json!({
            "upsert_scene": {
                "id": "office-wifi",
                "name": "Office Wi-Fi Renamed",
                "enabled": true,
                "matcher": { "kind": "ssid_exact", "value": "Corp-6G" },
                "action": { "mode": "direct", "system_proxy": true }
            }
        }),
    );
    assert_eq!(st, 200);
    assert_eq!(mod_preview["result"]["structuredContent"]["applied"], false);
    assert_eq!(
        mod_preview["result"]["structuredContent"]["needs_confirmation"],
        true
    );
    let (st, unrelated) = call(
        22,
        "verge_update_automation",
        serde_json::json!({ "active_probes_enabled": false }),
    );
    assert_eq!(st, 200);
    assert_eq!(unrelated["result"]["structuredContent"]["applied"], true);
    assert_eq!(
        unrelated["result"]["structuredContent"]["needs_confirmation"],
        false
    );

    // Mutual exclusion: network_scenes + upsert_scene rejected.
    let (st, bad_auto) = call(
        3,
        "verge_update_automation",
        serde_json::json!({
            "network_scenes": [],
            "delete_scene_id": "office-wifi"
        }),
    );
    assert_eq!(st, 200);
    assert_eq!(bad_auto["result"]["isError"], true);

    // Delete scene incrementally via delete_scene_id.
    let (st, auto2) = call(
        4,
        "verge_update_automation",
        serde_json::json!({ "delete_scene_id": "office-wifi" }),
    );
    assert_eq!(st, 200);
    assert_eq!(auto2["result"]["isError"], false);
    assert!(
        auto2["result"]["structuredContent"]["current"]["network_scenes"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Undo via verge_revert_last_change restores the deleted scene!
    let (st, rev_auto) = call(5, "verge_revert_last_change", serde_json::json!({}));
    assert_eq!(st, 200);
    assert_eq!(rev_auto["result"]["isError"], false);
    assert_eq!(
        rev_auto["result"]["structuredContent"]["change_kind"],
        "automation"
    );
    let (st, auto3) = call(6, "verge_get_automation", serde_json::json!({}));
    assert_eq!(st, 200);
    assert_eq!(
        auto3["result"]["structuredContent"]["network_scenes"][0]["id"],
        "office-wifi"
    );

    // 3. verge_revert_failover switches mock Mihomo PROXY group back from JP-01 -> HK-01!
    let (st, fo_rev) = call(
        7,
        "verge_revert_failover",
        serde_json::json!({ "event_id": "fo-evt-1" }),
    );
    assert_eq!(st, 200);
    assert_eq!(fo_rev["result"]["isError"], false);
    assert_eq!(fo_rev["result"]["structuredContent"]["group"], "PROXY");
    assert_eq!(
        fo_rev["result"]["structuredContent"]["restored_node"],
        "HK-01"
    );
    assert_eq!(selected_node.lock().unwrap().as_str(), "HK-01");

    // Re-reverting the same failover event is rejected as already reverted.
    let (st, fo_dup) = call(
        8,
        "verge_revert_failover",
        serde_json::json!({ "event_id": "fo-evt-1" }),
    );
    assert_eq!(st, 200);
    assert_eq!(fo_dup["result"]["isError"], true);

    // 4. Switch daemon MCP access_mode to ReadOnly and verify ALL 6 new write tools return HTTP 403!
    stop_pump.store(true, Ordering::Relaxed);
    let mut backend = pump_thread.join().unwrap();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    for (idx, (tool_name, args)) in [
        (
            "verge_update_system_proxy",
            serde_json::json!({ "add_bypass": ["ro.local"] }),
        ),
        (
            "verge_update_automation",
            serde_json::json!({ "observe_enabled": false }),
        ),
        (
            "verge_revert_failover",
            serde_json::json!({ "event_id": "fo-evt-1" }),
        ),
        (
            "verge_update_tailscale_settings",
            serde_json::json!({ "hostname": "ro-host" }),
        ),
        (
            "verge_update_app_settings",
            serde_json::json!({ "theme": "light" }),
        ),
        (
            "verge_update_geodata",
            serde_json::json!({ "kind": "geoip" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (st, _) = call(100 + idx as u64, tool_name, args);
        assert_eq!(st, 403, "ReadOnly daemon must block {tool_name} with 403");
    }

    stop_mock.store(true, Ordering::Relaxed);
    let _ = mock_thread.join();
    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&ctrl_sock);
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

fn recv_with_mcp_commits<T>(
    backend: &mut Backend,
    server: &Arc<IpcServer>,
    tray_state: &mut tray::TrayState,
    event_rx: &mpsc::Receiver<DaemonEvent>,
    mut rx: tokio::sync::oneshot::Receiver<Result<T, AppError>>,
) -> Result<T, AppError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match rx.try_recv() {
            Ok(result) => return result,
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                panic!("MCP task channel closed before replying");
            }
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {}
        }
        assert!(Instant::now() < deadline, "timed out waiting for MCP task");
        if let Ok(DaemonEvent::McpCommit(commit)) = event_rx.recv_timeout(Duration::from_millis(10))
        {
            super::mcp::handle_commit(backend, server, tray_state, *commit);
        }
    }
}

#[test]
fn daemon_mcp_v3_pac_redaction_proxy_worker_atomicity_fingerprint_drift_and_stale_gen() {
    use crate::domain::{
        AutoProxyState, ProxyEndpoint, ProxyProtocolState, SystemProxyServiceState,
        SystemProxySettings, SystemProxyState, SystemProxyTarget,
    };
    use crate::platform::SystemProxyPlatform;
    use std::sync::Mutex;

    // 1. External PAC URL redaction vs loopback preservation.
    assert_eq!(
        super::mcp::redact_pac_url("http://127.0.0.1:30000/proxy.pac"),
        "http://127.0.0.1:30000/proxy.pac"
    );
    assert_eq!(
        super::mcp::redact_pac_url("http://localhost:8080/proxy.pac"),
        "http://localhost:8080/proxy.pac"
    );
    assert_eq!(
        super::mcp::redact_pac_url("http://[::1]:8080/proxy.pac"),
        "http://[::1]:8080/proxy.pac"
    );
    assert_eq!(
        super::mcp::redact_pac_url(
            "https://user:pass@pac.corp.internal:8443/tenant/secret-token/proxy.pac?key=xyz"
        ),
        "https://pac.corp.internal:8443/[REDACTED]?[REDACTED]"
    );
    assert_eq!(
        super::mcp::redact_pac_url("http://10.0.0.5/corp/secret.pac"),
        "http://10.0.0.5/[REDACTED]"
    );
    assert_eq!(
        super::mcp::redact_pac_url("http://user:pass@127.0.0.1:8080/proxy.pac?secret=1"),
        "http://127.0.0.1:8080/[REDACTED]?[REDACTED]"
    );
    assert_eq!(super::mcp::redact_pac_url("not a url"), "[REDACTED_URL]");

    let proto_off = ProxyProtocolState {
        enabled: false,
        endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
    };
    let state_with_corp_pac = SystemProxyState {
        services: vec![SystemProxyServiceState {
            service: "Wi-Fi".into(),
            web: proto_off.clone(),
            secure_web: proto_off.clone(),
            socks: proto_off.clone(),
            auto_proxy: AutoProxyState {
                enabled: true,
                url: Some("https://user:pw@pac.corp.example/secret-org/p.pac?token=99".into()),
            },
            bypass: vec!["localhost".into()],
        }],
        recovery_pending: false,
    };
    let summarized = super::mcp::summarize_system_proxy_state(state_with_corp_pac);
    let pac_url = summarized.services[0].auto_proxy.url.as_deref().unwrap();
    assert_eq!(pac_url, "https://pac.corp.example/[REDACTED]?[REDACTED]");
    assert!(!pac_url.contains("secret-org"));
    assert!(!pac_url.contains("token=99"));
    assert!(!pac_url.contains("user:pw"));

    // 2. Full SystemProxySettings + verge_enabled + McpSystemProxyStateSummary fingerprint sensitivity.
    let base_settings = SystemProxySettings::default();
    let base_fp =
        super::mcp::compute_system_proxy_fingerprint_from_parts(&base_settings, false, &summarized)
            .unwrap();
    let mut diff_host = base_settings.clone();
    diff_host.host = "127.0.0.2".into();
    assert_ne!(
        base_fp,
        super::mcp::compute_system_proxy_fingerprint_from_parts(&diff_host, false, &summarized)
            .unwrap()
    );
    let mut diff_guard = base_settings.clone();
    diff_guard.guard_enabled = true;
    assert_ne!(
        base_fp,
        super::mcp::compute_system_proxy_fingerprint_from_parts(&diff_guard, false, &summarized)
            .unwrap()
    );
    let mut diff_pac_script = base_settings.clone();
    diff_pac_script.pac_script = "function FindProxyForURL(u, h) { return \"DIRECT\"; }".into();
    assert_ne!(
        base_fp,
        super::mcp::compute_system_proxy_fingerprint_from_parts(
            &diff_pac_script,
            false,
            &summarized
        )
        .unwrap()
    );
    assert_ne!(
        base_fp,
        super::mcp::compute_system_proxy_fingerprint_from_parts(&base_settings, true, &summarized)
            .unwrap()
    );
    let mut drifted_live = summarized.clone();
    drifted_live.services[0].bypass.push("drifted.local".into());
    assert_ne!(
        base_fp,
        super::mcp::compute_system_proxy_fingerprint_from_parts(
            &base_settings,
            false,
            &drifted_live
        )
        .unwrap()
    );

    // 3. Isolated worker atomicity, full enable/disable restore, and non-swallowed rollback failure.
    struct FakePlatformState {
        current: SystemProxyState,
        recovery: Option<SystemProxyState>,
        fail_disable: bool,
        sabotage_on_disable: Option<PathBuf>,
    }
    struct FakePlatform(Arc<Mutex<FakePlatformState>>);
    impl SystemProxyPlatform for FakePlatform {
        fn configure(
            &mut self,
            _: &[String],
            target: &SystemProxyTarget,
        ) -> Result<SystemProxyState, AppError> {
            let mut p = self.0.lock().unwrap();
            if p.recovery.is_none() {
                p.recovery = Some(p.current.clone());
            }
            let svc = &mut p.current.services[0];
            match target {
                SystemProxyTarget::Manual { endpoint, bypass } => {
                    for proto in [&mut svc.web, &mut svc.secure_web, &mut svc.socks] {
                        *proto = ProxyProtocolState {
                            enabled: true,
                            endpoint: endpoint.clone(),
                        };
                    }
                    svc.auto_proxy.enabled = false;
                    svc.bypass = bypass.clone();
                }
                SystemProxyTarget::Pac { url } => {
                    svc.web.enabled = false;
                    svc.secure_web.enabled = false;
                    svc.socks.enabled = false;
                    svc.auto_proxy = AutoProxyState {
                        enabled: true,
                        url: Some(url.clone()),
                    };
                }
            }
            p.current.recovery_pending = true;
            Ok(p.current.clone())
        }
        fn state(&mut self, _: &[String]) -> Result<SystemProxyState, AppError> {
            Ok(self.0.lock().unwrap().current.clone())
        }
        fn recovery_pending(&self) -> bool {
            self.0.lock().unwrap().recovery.is_some()
        }
        fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
            self.0.lock().unwrap().current = state.clone();
            Ok(())
        }
        fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
            let mut p = self.0.lock().unwrap();
            if let Some(old) = p.recovery.take() {
                p.current = old;
            }
            Ok(p.current.clone())
        }
        fn disable(&mut self, _: &[String]) -> Result<SystemProxyState, AppError> {
            let mut p = self.0.lock().unwrap();
            if let Some(path) = p.sabotage_on_disable.take() {
                let _ = fs::remove_file(&path);
                fs::create_dir(&path).unwrap();
            }
            if p.fail_disable {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "simulated disable failure",
                ));
            }
            if let Some(old) = p.recovery.take() {
                p.current = old;
            }
            Ok(p.current.clone())
        }
        fn list_network_services(&mut self) -> Result<Vec<String>, AppError> {
            Ok(vec!["Wi-Fi".into()])
        }
    }

    let worker_dir =
        super::tests::temp_socket_dir().join(format!("vmcp-v3-sp-worker-{}", std::process::id()));
    let _ = fs::remove_dir_all(&worker_dir);
    fs::create_dir_all(&worker_dir).unwrap();
    let mut settings_store = crate::config::FileSettingsStore::open(&worker_dir).unwrap();
    let fake_state = Arc::new(Mutex::new(FakePlatformState {
        current: SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: proto_off.clone(),
                secure_web: proto_off.clone(),
                socks: proto_off,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec![],
            }],
            recovery_pending: false,
        },
        recovery: None,
        fail_disable: false,
        sabotage_on_disable: None,
    }));
    let mut proxy = crate::application::PlatformSystemProxy::new(
        FakePlatform(fake_state.clone()),
        vec!["Wi-Fi".into()],
    )
    .unwrap();
    let mut session = super::system_proxy::ProxySession::default();

    // Enable system proxy + update bypass atomically.
    let mut enabled_settings = (*settings_store.get().system_proxy).clone();
    enabled_settings.bypass = vec!["corp.local".into()];
    super::mcp::apply_system_proxy_worker(
        &mut proxy,
        &mut settings_store,
        &mut session,
        &worker_dir,
        &enabled_settings,
        true,
        Some(7897),
    )
    .unwrap();
    assert!(settings_store.system_proxy_enabled());
    assert!(proxy.state().unwrap().unified_enabled());
    assert_eq!(settings_store.get().system_proxy.bypass, vec!["corp.local"]);

    // Disable with new settings where BOTH disable AND compensating rollback fail -> MUST report rollback error!
    let mut disable_settings = enabled_settings.clone();
    disable_settings.bypass = vec!["other.local".into()];
    {
        let mut guard = fake_state.lock().unwrap();
        guard.fail_disable = true;
        guard.sabotage_on_disable =
            Some(crate::config::DataPaths::new(&worker_dir).settings_file());
    }
    let err = super::mcp::apply_system_proxy_worker(
        &mut proxy,
        &mut settings_store,
        &mut session,
        &worker_dir,
        &disable_settings,
        false,
        Some(7897),
    )
    .expect_err("disable + rollback failure must surface error");
    assert!(
        err.message.contains("simulated disable failure"),
        "unexpected error: {}",
        err.message
    );
    assert!(
        err.message
            .contains("rollback of system_proxy settings failed"),
        "rollback failure MUST NOT be swallowed: {}",
        err.message
    );
    let _ = fs::remove_dir_all(&worker_dir);

    // 4. End-to-end system proxy drift protection & stale listener_generation rejection at McpCommit.
    let (mut backend, dir) = super::tests::test_backend("mcp-v3-sp-drift");
    backend.config.helper_socket = unique_sock("mcp-v3-sp-drift-helper");
    seed_profile(&mut backend);
    let socket = unique_sock("mcp-v3-sp-drift");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let (event_tx, event_rx) = mpsc::channel();
    let mut tray_state = tray::TrayState::new();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth_rw = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateSystemProxy {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpUpdateSystemProxyInput {
                add_bypass: Some(vec!["drift-test.local".into()]),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let updated =
        recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx).unwrap();
    assert!(updated.applied);
    assert!(!backend.proxy_job_running);

    // Out-of-band edit to SystemProxySettings causes fingerprint drift -> revert MUST fail with Conflict!
    let mut mutated = backend.settings.get().clone();
    mutated.system_proxy.guard_interval_secs = 99;
    backend.settings.update(mutated).unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let drift_err = recv_with_mcp_commits(&mut backend, &server, &mut tray_state, &event_rx, rx)
        .expect_err("drifted SystemProxySettings must abort undo");
    assert_eq!(drift_err.code, ErrorCode::Conflict);
    assert!(!backend.proxy_job_running);

    // Bump listener_generation -> FinishSystemProxy with stale auth MUST fail with PermissionDenied!
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    backend.proxy_job_running = true;
    let cloned_settings = backend.settings.clone();
    let prev_sp = (*backend.settings.get().system_proxy).clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::FinishSystemProxy {
            auth: auth_rw,
            settings: cloned_settings,
            session: super::system_proxy::ProxySession::default(),
            refreshed_services: None,
            previous_settings: prev_sp,
            previous_enabled: false,
            is_high_impact: false,
            changes_summary: vec!["guard_enabled: false -> true".into()],
            result: Ok(summarized),
            reply: tx,
        },
    );
    let stale_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(stale_err.code, ErrorCode::PermissionDenied);
    assert!(!backend.proxy_job_running);

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_v2_update_yaml_preserves_redacted_credentials_and_rejects_unresolved_placeholders() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-cred-preserve");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let local_id = ProfileId::parse("cred_local").unwrap();
    let original_yaml = r#"mixed-port: 7897
mode: rule
authentication:
  - "alice:TopSecretAuth999"
proxies:
  - name: Existing-Reality
    type: vless
    server: 1.2.3.4
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    password: REAL_NODE_PASSWORD_111
    obfs-password: REAL_OBFS_PW_222
    auth-str: REAL_AUTH_STR_333
    reality-opts:
      public-key: REAL_PUBLIC_KEY_444
      short-id: REAL_SHORT_ID_555
proxy-providers:
  my-sub:
    type: http
    url: https://provider.example/sub?token=REAL_PROV_TOK_666
    header:
      Authorization:
        - Bearer REAL_PROV_HDR_777
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - Existing-Reality
rules:
  - MATCH,PROXY
"#;
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: local_id.clone(),
            name: "Cred Local".into(),
            yaml: original_yaml.into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&local_id).unwrap();

    let socket = unique_sock("mcp-v2-cred-preserve");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // 1. Read redacted YAML via verge_get_profile_detail.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetProfileDetail {
            profile_id: Some(local_id.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    let detail = rx.blocking_recv().unwrap().unwrap();
    for secret in [
        "TopSecretAuth999",
        "REAL_NODE_PASSWORD_111",
        "REAL_OBFS_PW_222",
        "REAL_AUTH_STR_333",
        "REAL_PUBLIC_KEY_444",
        "REAL_SHORT_ID_555",
        "REAL_PROV_TOK_666",
        "REAL_PROV_HDR_777",
    ] {
        assert!(
            !detail.yaml.contains(secret),
            "secret '{secret}' leaked in profile detail: {}",
            detail.yaml
        );
    }

    // 2. Round-trip the redacted YAML with an added rule & new node (real password):
    // existing node/provider/top-level [REDACTED] values MUST be restored to real credentials!
    let mut edited: serde_yaml::Value = serde_yaml::from_str(&detail.yaml).unwrap();
    edited["proxies"]
        .as_sequence_mut()
        .unwrap()
        .push(serde_yaml::from_str(
            "name: Brand-New-Node\ntype: ss\nserver: 9.9.9.9\nport: 443\ncipher: aes-128-gcm\npassword: NEW_NODE_REAL_PW_888\n",
        ).unwrap());
    edited["rules"].as_sequence_mut().unwrap().insert(
        0,
        serde_yaml::Value::String("DOMAIN,example.org,DIRECT".into()),
    );
    let edited_yaml = serde_yaml::to_string(&edited).unwrap();
    assert!(edited_yaml.contains("[REDACTED]"));

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: local_id.as_str().into(),
            yaml: edited_yaml,
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    let updated = rx.blocking_recv().unwrap().unwrap();
    assert!(updated.applied);

    let saved_yaml = backend.profiles.yaml(&local_id).unwrap();
    assert!(
        !saved_yaml.contains("[REDACTED]"),
        "placeholder must never be written to disk: {saved_yaml}"
    );
    for secret in [
        "TopSecretAuth999",
        "11111111-2222-3333-4444-555555555555",
        "REAL_NODE_PASSWORD_111",
        "REAL_OBFS_PW_222",
        "REAL_AUTH_STR_333",
        "REAL_PUBLIC_KEY_444",
        "REAL_SHORT_ID_555",
        "REAL_PROV_TOK_666",
        "REAL_PROV_HDR_777",
        "NEW_NODE_REAL_PW_888",
        "DOMAIN,example.org,DIRECT",
    ] {
        assert!(
            saved_yaml.contains(secret),
            "expected restored/new value '{secret}' on disk: {saved_yaml}"
        );
    }

    // 3. Adding a new/renamed node carrying [REDACTED] MUST be rejected without mutating disk.
    let mut bad_update: serde_yaml::Value = serde_yaml::from_str(&detail.yaml).unwrap();
    bad_update["proxies"]
        .as_sequence_mut()
        .unwrap()
        .push(serde_yaml::from_str(
            "name: Unresolved-Node\ntype: ss\nserver: 8.8.8.8\nport: 443\ncipher: aes-128-gcm\npassword: \"[REDACTED]\"\n",
        ).unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: local_id.as_str().into(),
            yaml: serde_yaml::to_string(&bad_update).unwrap(),
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    let err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("Unresolved-Node"));
    assert_eq!(backend.profiles.yaml(&local_id).unwrap(), saved_yaml);

    // 4. verge_create_local_profile with [REDACTED] MUST also be rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::CreateLocalProfile {
            auth,
            name: "Bad New Local".into(),
            yaml: "mixed-port: 7897\nmode: rule\nproxies:\n  - name: P1\n    type: ss\n    server: 1.1.1.1\n    port: 443\n    cipher: aes-128-gcm\n    password: \"[REDACTED]\"\n".into(),
            activate: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(backend.profiles.list().len(), 1);

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_v2_preview_script_blocks_exfiltration_and_has_zero_prod_disk_side_effects() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-preview-exfil-and-isolated");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("secret_sub").unwrap();
    let secret_yaml = r#"mixed-port: 7897
mode: rule
authentication:
  - "admin:EXFIL_AUTH_PASS_111"
proxies:
  - name: Secret-Node
    type: vless
    server: 1.2.3.4
    port: 443
    uuid: aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee
    password: EXFIL_NODE_PW_222
    obfs-password: EXFIL_OBFS_PW_333
    private-key: EXFIL_PRIV_KEY_444
    auth-str: EXFIL_AUTH_STR_555
    reality-opts:
      public-key: EXFIL_PUB_KEY_666
      short-id: EXFIL_SHORT_ID_777
proxy-providers:
  sub:
    type: http
    url: https://sub.secret.example/dl?token=EXFIL_PROV_TOK_888
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - Secret-Node
rules:
  - MATCH,PROXY
"#;
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: profile_id.clone(),
            name: "Secret Sub".into(),
            yaml: secret_yaml.into(),
            source: ProfileSource::Remote {
                url: "https://remote.example/sub?token=EXFIL_REMOTE_URL_999".into(),
            },
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();
    backend.refresh_sensitive_values();

    // Put a sensitive MergeConfig rule AND a global script containing a tokenized URL.
    backend
        .profiles
        .set_merge_yaml(
            "authentication:\n  - \"bob:MERGE_AUTH_SECRET_123\"\ntuic-server:\n  users:\n    u1: MERGE_TUIC_SECRET_456\n",
        )
        .unwrap();
    let global_js = "function main(config) {\n  // https://sub.example.com/get?token=SCRIPT_URL_TOK_789&flag=clash\n  return config;\n}\n";
    backend
        .profiles
        .set_script(
            None,
            &crate::script::ProfileScript {
                draft: global_js.into(),
                active: Some(global_js.into()),
                ..Default::default()
            },
        )
        .unwrap();
    // Warm production script cache once so we can verify previews never write or evict it.
    let _ = backend.profiles.merged_yaml(&profile_id).unwrap();

    let paths = crate::config::DataPaths::new(&dir);
    let compiled_dir = paths.compiled_profile_dir(profile_id.as_str());
    let candidates_dir = paths.compiled_dir();
    let mihomo_dir = paths.mihomo_work_dir();
    let snapshot_dir = |path: &std::path::Path| -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut map = std::collections::BTreeMap::new();
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    map.insert(
                        entry.file_name().to_string_lossy().into_owned(),
                        fs::read(entry.path()).unwrap_or_default(),
                    );
                }
            }
        }
        map
    };
    let compiled_before = snapshot_dir(&compiled_dir);
    assert!(
        !compiled_before.is_empty(),
        "production script cache should be populated"
    );
    let candidates_before = snapshot_dir(&candidates_dir);
    let mihomo_existed_before = mihomo_dir.exists();

    let socket = unique_sock("mcp-v2-preview-exfil");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();

    // 1. verge_get_global_layers MUST redact MergeConfig rule values for sensitive keys
    // and redact tokenized URLs inside global script text while preserving JS structure.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let layers = rx.blocking_recv().unwrap().unwrap();
    assert!(
        !layers.merge_yaml.contains("MERGE_AUTH_SECRET_123"),
        "MergeConfig authentication leaked: {}",
        layers.merge_yaml
    );
    assert!(
        !layers.merge_yaml.contains("MERGE_TUIC_SECRET_456"),
        "MergeConfig tuic-server leaked: {}",
        layers.merge_yaml
    );
    assert!(layers.merge_yaml.contains("[REDACTED]"));
    let active_src = layers.global_script_active.as_deref().unwrap_or_default();
    assert!(!active_src.contains("SCRIPT_URL_TOK_789"));
    assert!(active_src.contains("token=[REDACTED]&flag=clash"));
    assert!(active_src.contains("function main(config)"));

    // 2. verge_preview_script exfiltration via console.log MUST see only [REDACTED]!
    let log_exfil_script = r#"
function main(config) {
  console.log("PROXIES=" + JSON.stringify(config.proxies));
  console.log("PROVIDERS=" + JSON.stringify(config["proxy-providers"]));
  console.log("AUTH=" + JSON.stringify(config.authentication));
  return config;
}
"#;
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewScript {
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            script: log_exfil_script.into(),
            enabled: true,
            reply: tx,
        },
    );
    let preview_out = rx.blocking_recv().unwrap().unwrap();
    let preview_json = serde_json::to_string(&preview_out).unwrap();
    for secret in [
        "EXFIL_AUTH_PASS_111",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
        "EXFIL_NODE_PW_222",
        "EXFIL_OBFS_PW_333",
        "EXFIL_PRIV_KEY_444",
        "EXFIL_AUTH_STR_555",
        "EXFIL_PUB_KEY_666",
        "EXFIL_SHORT_ID_777",
        "EXFIL_PROV_TOK_888",
        "EXFIL_REMOTE_URL_999",
        "MERGE_AUTH_SECRET_123",
        "MERGE_TUIC_SECRET_456",
    ] {
        assert!(
            !preview_json.contains(secret),
            "secret '{secret}' leaked via verge_preview_script: {preview_json}"
        );
    }
    assert!(
        preview_out
            .console_logs
            .iter()
            .any(|l| l.contains("[REDACTED]"))
    );

    // 3. Exfiltration via thrown exception MUST also leak zero secrets.
    let throw_exfil_script =
        "function main(config) { throw new Error('LEAK:' + JSON.stringify(config.proxies)); }";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewScript {
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            script: throw_exfil_script.into(),
            enabled: true,
            reply: tx,
        },
    );
    let err_msg = rx.blocking_recv().unwrap().unwrap_err().message;
    for secret in [
        "EXFIL_NODE_PW_222",
        "EXFIL_PUB_KEY_666",
        "EXFIL_SHORT_ID_777",
        "EXFIL_PRIV_KEY_444",
        "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
    ] {
        assert!(
            !err_msg.contains(secret),
            "secret '{secret}' leaked in thrown error: {err_msg}"
        );
    }

    // 4. Run 6 distinct previews + PreviewProfileMerged and confirm ZERO writes/evictions in prod dirs.
    for i in 0..6 {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::PreviewScript {
                scope: "profile".into(),
                profile_id: Some(profile_id.as_str().into()),
                script: format!("function main(c){{ c['x-probe'] = {i}; return c; }}"),
                enabled: true,
                reply: tx,
            },
        );
        assert!(rx.blocking_recv().unwrap().is_ok());
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewProfileMerged {
            profile_id: Some(profile_id.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().mihomo_valid);

    assert_eq!(
        snapshot_dir(&compiled_dir),
        compiled_before,
        "read-only previews must never write to or evict production compiled script cache"
    );
    assert_eq!(
        snapshot_dir(&candidates_dir),
        candidates_before,
        "read-only previews must never write candidate files to production profiles/candidates/"
    );
    assert_eq!(
        mihomo_dir.exists(),
        mihomo_existed_before,
        "read-only previews must not create or mutate production data_dir/mihomo"
    );

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_v2_blocks_dangerous_keys_and_revalidates_auth_after_slow_precheck() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-keys-and-reauth");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let active_id = ProfileId::parse("active_local").unwrap();
    let inactive_id = ProfileId::parse("inactive_local").unwrap();
    let base_yaml = "mixed-port: 7897\nmode: rule\nrules:\n  - MATCH,DIRECT\n";
    for (id, name) in [(&active_id, "Active"), (&inactive_id, "Inactive")] {
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: name.into(),
                yaml: base_yaml.into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
    }
    backend.profiles.select(&active_id).unwrap();

    let socket = unique_sock("mcp-v2-keys-reauth");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // 1. Dangerous inbound/control keys MUST be rejected on all 4 write tools (even inactive profiles).
    for dangerous_snippet in [
        "external-controller: 0.0.0.0:9090\n",
        "secret: evil-secret\n",
        "tuic-server:\n  enable: true\n",
        "ss-config: ss://aes-128-gcm:pw@0.0.0.0:8388\n",
        "vmess-config: vmess://0.0.0.0:10086\n",
    ] {
        let evil_yaml = format!("{base_yaml}{dangerous_snippet}");
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::CreateLocalProfile {
                auth: auth.clone(),
                name: "Evil Create".into(),
                yaml: evil_yaml.clone(),
                activate: false,
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::PermissionDenied
        );

        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::UpdateProfileYaml {
                auth: auth.clone(),
                profile_id: inactive_id.as_str().into(),
                yaml: evil_yaml,
                allow_remote_overwrite: false,
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::PermissionDenied
        );
    }

    // 2. Active-affecting writes changing protected network keys MUST be rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::CreateLocalProfile {
            auth: auth.clone(),
            name: "Port Hijack".into(),
            yaml: "mixed-port: 9999\nmode: rule\nrules:\n  - MATCH,DIRECT\n".into(),
            activate: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: active_id.as_str().into(),
            script: "function main(c){ c['allow-lan'] = true; return c; }".into(),
            enabled: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetGlobalScript {
            auth: auth.clone(),
            script: "function main(c){ c['external-controller'] = '0.0.0.0:9090'; return c; }"
                .into(),
            enabled: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // 3. Concurrent token rotation during slow mihomo -t precheck MUST block commit!
    let marker = dir.join("mihomo-entered.flag");
    #[cfg(unix)]
    let slow_validator = {
        let script = dir.join("slow-mihomo.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\ntouch \"{}\"\nsleep 0.25\nexit 0\n",
                marker.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    };
    #[cfg(not(unix))]
    let slow_validator = {
        let script = dir.join("slow-mihomo.cmd");
        fs::write(
            &script,
            format!(
                "@echo off\r\ntype nul > \"{}\"\r\nping -n 2 127.0.0.1 >nul\r\nexit /b 0\r\n",
                marker.display()
            ),
        )
        .unwrap();
        script
    };
    backend.config.binary = slow_validator;

    let shared_state = backend.mcp.shared_state();
    let revoker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = shared_state.rotate_static_token();
    });

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth,
            profile_id: inactive_id.as_str().into(),
            yaml: "mixed-port: 7897\nmode: global\nrules:\n  - MATCH,DIRECT\n".into(),
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    revoker.join().unwrap();
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied,
        "token rotated during slow precheck must block final write commit"
    );
    assert_eq!(backend.profiles.yaml(&inactive_id).unwrap(), base_yaml);

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_v2_undo_rejects_external_drift_and_atomic_script_failure_preserves_state() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-undo-drift-and-atomic");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("main_local").unwrap();
    let v1_yaml = "mixed-port: 7897\nmode: rule\nrules:\n  - MATCH,DIRECT\n";
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: profile_id.clone(),
            name: "Main Local".into(),
            yaml: v1_yaml.into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let socket = unique_sock("mcp-v2-drift-atomic");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // 1. Update profile YAML via MCP, then simulate an external UI edit -> undo MUST reject!
    let v2_yaml = "mixed-port: 7897\nmode: global\nrules:\n  - MATCH,DIRECT\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: profile_id.as_str().into(),
            yaml: v2_yaml.into(),
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    let snap_yaml = rx
        .blocking_recv()
        .unwrap()
        .unwrap()
        .snapshot_id
        .expect("yaml undo snapshot");

    let ui_yaml = "mixed-port: 7897\nmode: direct\nrules:\n  - MATCH,DIRECT\n";
    backend
        .profiles
        .replace_yaml(&profile_id, ui_yaml, 100)
        .unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: Some(snap_yaml),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );
    assert_eq!(
        backend.profiles.yaml(&profile_id).unwrap(),
        ui_yaml,
        "stale undo must never overwrite external UI edits"
    );

    // 2. CreateLocalProfile -> externally deleted & recreated with the SAME ID and identical YAML
    // -> undo MUST detect instance drift and NOT delete the recreated profile!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::CreateLocalProfile {
            auth: auth.clone(),
            name: "Reused Slot".into(),
            yaml: v1_yaml.into(),
            activate: false,
            reply: tx,
        },
    );
    let created = rx.blocking_recv().unwrap().unwrap();
    let reused_id = ProfileId::parse(&created.profile_id).unwrap();
    let create_snap = created.snapshot_id.expect("create snapshot");

    backend.profiles.delete(&reused_id).unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: reused_id.clone(),
            name: "Reused Slot".into(),
            yaml: v1_yaml.into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: Some(create_snap),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );
    assert!(
        backend.profiles.list().iter().any(|p| p.id == reused_id),
        "stale create_local_profile undo must never delete a recreated profile sharing the same ID"
    );

    // 3. Atomic script writes: failed draft/mihomo validation MUST NOT disable active script or leave partial draft.
    let good_script = "function main(c){ c['x-ok'] = 1; return c; }";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: profile_id.as_str().into(),
            script: good_script.into(),
            enabled: true,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_ok());

    // Disabling with invalid JS draft must fail BEFORE disabling the active script!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: profile_id.as_str().into(),
            script: "function main(c){ broken syntax !!!".into(),
            enabled: false,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_err());
    let saved_script = backend.profiles.script(Some(&profile_id)).unwrap();
    assert_eq!(saved_script.active.as_deref(), Some(good_script));
    assert_eq!(saved_script.draft, good_script);

    // Failing mihomo -t validation must also leave active script & draft completely untouched.
    backend.config.binary = super::tests::test_validator_binary(&dir, false);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: profile_id.as_str().into(),
            script: "function main(c){ c['x-new'] = 2; return c; }".into(),
            enabled: true,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_err());
    let saved_after_fail = backend.profiles.script(Some(&profile_id)).unwrap();
    assert_eq!(saved_after_fail.active.as_deref(), Some(good_script));
    assert_eq!(saved_after_fail.draft, good_script);

    // 4. Transactional network settings: failed TUN toggle leaves CoreNetworkSettings unchanged.
    let core_before = backend.profiles.network_settings().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkSettings {
            auth,
            input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                log_level: Some("debug".into()),
                tun_enabled: Some(true),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_err());
    assert_eq!(
        backend.profiles.network_settings().unwrap(),
        core_before,
        "failed composite network update must not leave partial CoreNetworkSettings persisted"
    );

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

fn assert_no_bak_files(root: &std::path::Path) {
    fn walk(dir: &std::path::Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path);
            } else {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                assert!(
                    !name.ends_with(".bak"),
                    "unexpected .bak file left behind: {}",
                    path.display()
                );
            }
        }
    }
    walk(root);
}

#[test]
fn daemon_mcp_v2_redaction_boa_preview_script_and_remote_soft_guidance() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-preview-redact");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let active_id = ProfileId::parse("active_local").unwrap();
    let inactive_remote_id = ProfileId::parse("inactive_remote").unwrap();
    let sub_url = "https://sub.secret.example/api/v1?token=SUB_SECRET_999";
    let secret_yaml = "\
mixed-port: 7897
mode: rule
secret: CONTROLLER_SECRET_666
authentication:
  - admin:AUTH_PASS_555
tuic-server:
  users:
    u1: TUIC_USER_PW_444
proxies:
  - name: HK-01
    type: vmess
    server: 1.2.3.4
    port: 443
    uuid: 11111111-2222-3333-4444-555555555555
    password: NODE_SECRET_PW_111
    private-key: WG_PRIVATE_KEY_SECRET_222
    key-passphrase: PASSPHRASE_SECRET_333
    ws-headers:
      Authorization: Bearer WS_HEADER_SECRET_000
proxy-providers:
  provider1:
    type: http
    url: https://provider.secret.example/sub?token=PROV_TOK_777
    header:
      Authorization:
        - Bearer PROV_HDR_888
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - HK-01
rules:
  - MATCH,PROXY
";
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: active_id.clone(),
            name: "Active Local".into(),
            yaml: "mixed-port: 7897\nmode: rule\nrules:\n  - MATCH,DIRECT\n".into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: inactive_remote_id.clone(),
            name: "Inactive Remote Sub".into(),
            yaml: secret_yaml.into(),
            source: ProfileSource::Remote {
                url: sub_url.into(),
            },
            update_policy: UpdatePolicy::Interval { seconds: 3600 },
        })
        .unwrap();
    backend.profiles.select(&active_id).unwrap();

    let socket = unique_sock("mcp-v2-redact");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // 1. Reading an INACTIVE profile via verge_get_profile_detail must scrub every secret.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetProfileDetail {
            profile_id: Some(inactive_remote_id.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    let detail = rx.blocking_recv().unwrap().unwrap();
    assert!(!detail.is_active);
    assert_eq!(detail.source_kind, "remote");
    assert!(detail.auto_update_enabled);
    assert_eq!(detail.update_interval_minutes, Some(60));
    assert_eq!(detail.proxy_count, 1);
    assert_eq!(detail.proxy_group_count, 1);
    assert_eq!(detail.rule_count, 1);
    let detail_json = serde_json::to_string(&detail).unwrap();
    for secret in [
        "SUB_SECRET_999",
        "sub.secret.example",
        "CONTROLLER_SECRET_666",
        "AUTH_PASS_555",
        "TUIC_USER_PW_444",
        "11111111-2222-3333-4444-555555555555",
        "NODE_SECRET_PW_111",
        "WG_PRIVATE_KEY_SECRET_222",
        "PASSPHRASE_SECRET_333",
        "WS_HEADER_SECRET_000",
        "PROV_TOK_777",
        "PROV_HDR_888",
    ] {
        assert!(
            !detail_json.contains(secret),
            "secret '{secret}' leaked in verge_get_profile_detail: {detail_json}"
        );
    }

    // 2. verge_get_global_layers & verge_preview_profile_merged on inactive profile.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let layers = rx.blocking_recv().unwrap().unwrap();
    assert!(!layers.global_script_enabled);
    assert_eq!(layers.merge_rule_count, 0);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewProfileMerged {
            profile_id: Some(inactive_remote_id.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    let merged_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(merged_preview.mihomo_valid);
    assert!(!merged_preview.is_active);
    assert!(!merged_preview.merged_yaml.contains("NODE_SECRET_PW_111"));
    assert!(!merged_preview.merged_yaml.contains("SUB_SECRET_999"));

    // 3. verge_preview_script runs real Boa sandbox, produces diff, and never mutates disk.
    let good_script = r#"
function main(config, profileName, context) {
  console.log("transforming", profileName, context.profileId);
  config.proxies = config.proxies || [];
  config.proxies.push({
    name: "Custom-JP",
    type: "ss",
    server: "5.6.7.8",
    port: 443,
    cipher: "aes-128-gcm",
    password: "INLINE_SCRIPT_SECRET_XYZ"
  });
  config["proxy-groups"] = (config["proxy-groups"] || []).map(function(g) {
    if (g.name === "PROXY") {
      g.proxies = ["Custom-JP", ...(g.proxies || [])];
    }
    return g;
  });
  config.rules = ["DOMAIN-SUFFIX,openai.com,PROXY", ...(config.rules || [])];
  return config;
}
"#;
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewScript {
            scope: "profile".into(),
            profile_id: Some(inactive_remote_id.as_str().into()),
            script: good_script.into(),
            enabled: true,
            reply: tx,
        },
    );
    let script_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(script_preview.mihomo_valid);
    assert_eq!(script_preview.diff.proxies_added, vec!["Custom-JP"]);
    assert_eq!(script_preview.diff.proxy_groups_modified, vec!["PROXY"]);
    assert_eq!(script_preview.diff.rule_count_before, 1);
    assert_eq!(script_preview.diff.rule_count_after, 2);
    assert!(
        script_preview
            .diff
            .rules_added_sample
            .contains(&"DOMAIN-SUFFIX,openai.com,PROXY".to_owned())
    );
    assert!(
        !script_preview
            .diff
            .diff_preview
            .contains("INLINE_SCRIPT_SECRET_XYZ")
    );
    assert!(!script_preview.console_logs.is_empty());
    assert!(
        backend
            .profiles
            .script(Some(&inactive_remote_id))
            .unwrap()
            .active
            .is_none(),
        "preview must not modify stored scripts on disk"
    );

    // Broken JS syntax must fail cleanly in Boa without touching disk.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PreviewScript {
            scope: "profile".into(),
            profile_id: Some(inactive_remote_id.as_str().into()),
            script: "function main(c) { broken syntax !!!".into(),
            enabled: true,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_err());

    // 4. verge_update_profile_yaml on remote profile defaults to soft guidance without writing.
    let replacement_yaml = "mixed-port: 7897\nmode: global\nrules:\n  - MATCH,DIRECT\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: inactive_remote_id.as_str().into(),
            yaml: replacement_yaml.into(),
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    let soft_guide = rx.blocking_recv().unwrap().unwrap();
    assert!(!soft_guide.applied);
    assert!(soft_guide.needs_confirmation);
    assert_eq!(
        soft_guide.recommended_tool.as_deref(),
        Some("verge_set_profile_script")
    );
    assert_eq!(
        backend.profiles.yaml(&inactive_remote_id).unwrap(),
        secret_yaml,
        "soft guidance must not overwrite remote profile YAML"
    );

    // With allow_remote_overwrite=true it applies and records an undo snapshot.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: inactive_remote_id.as_str().into(),
            yaml: replacement_yaml.into(),
            allow_remote_overwrite: true,
            reply: tx,
        },
    );
    let overwritten = rx.blocking_recv().unwrap().unwrap();
    assert!(overwritten.applied);
    assert!(!overwritten.needs_confirmation);
    assert!(overwritten.snapshot_id.is_some());
    assert_eq!(
        backend.profiles.yaml(&inactive_remote_id).unwrap(),
        replacement_yaml
    );

    // 5. verge_update_profile_meta updates remote interval & rejects auto-update on local profiles.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileMeta {
            auth: auth.clone(),
            profile_id: active_id.as_str().into(),
            name: None,
            auto_update_enabled: Some(true),
            update_interval_minutes: Some(30),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileMeta {
            auth,
            profile_id: inactive_remote_id.as_str().into(),
            name: Some("Renamed Sub".into()),
            auto_update_enabled: Some(true),
            update_interval_minutes: Some(120),
            reply: tx,
        },
    );
    let meta_out = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(meta_out.name, "Renamed Sub");
    assert_eq!(meta_out.update_interval_minutes, Some(120));

    assert_no_bak_files(&dir);
    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_v2_destructive_confirmation_network_risk_and_bounded_five_undo() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-undo-network-delete");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let active_id = ProfileId::parse("main_local").unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: active_id.clone(),
            name: "Main Local".into(),
            yaml: "mixed-port: 7897\nmode: rule\nrules:\n  - MATCH,DIRECT\n".into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&active_id).unwrap();

    let socket = unique_sock("mcp-v2-undo");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // 1. Create a local profile (undo_1).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::CreateLocalProfile {
            auth: auth.clone(),
            name: "Secondary Local".into(),
            yaml: "mixed-port: 7897\nmode: rule\nrules:\n  - MATCH,DIRECT\n".into(),
            activate: false,
            reply: tx,
        },
    );
    let created = rx.blocking_recv().unwrap().unwrap();
    assert!(!created.activated);
    assert_eq!(created.snapshot_id.as_deref(), Some("undo_1"));
    let secondary_id = created.profile_id;

    // 2. Delete protection: cannot delete active profile; inactive requires confirmed=true.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::DeleteProfile {
            auth: auth.clone(),
            profile_id: active_id.as_str().into(),
            confirmed: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::DeleteProfile {
            auth: auth.clone(),
            profile_id: secondary_id.clone(),
            confirmed: false,
            reply: tx,
        },
    );
    let del_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!del_preview.deleted);
    assert!(del_preview.needs_confirmation);
    assert_eq!(del_preview.risk, "destructive");
    assert!(del_preview.impact_warning.is_some());
    assert_eq!(backend.profiles.list().len(), 2);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::DeleteProfile {
            auth: auth.clone(),
            profile_id: secondary_id,
            confirmed: true,
            reply: tx,
        },
    );
    let del_done = rx.blocking_recv().unwrap().unwrap();
    assert!(del_done.deleted);
    assert!(!del_done.needs_confirmation);
    assert_eq!(backend.profiles.list().len(), 1);

    // 3. Network settings: low-risk applies directly (undo_2); high-risk gates on confirmed=true.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                log_level: Some("debug".into()),
                unified_delay: Some(false),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let low_risk = rx.blocking_recv().unwrap().unwrap();
    assert!(low_risk.applied);
    assert!(!low_risk.needs_confirmation);
    assert_eq!(low_risk.risk, "low");
    assert_eq!(low_risk.current_settings.log_level, "debug");
    assert!(!low_risk.current_settings.unified_delay);
    assert_eq!(low_risk.snapshot_id.as_deref(), Some("undo_2"));

    // High-risk without confirmed=true MUST return preview and leave settings unchanged.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                mixed_port: Some(7899),
                dns_override_enabled: Some(true),
                confirmed: Some(false),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let high_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!high_preview.applied);
    assert!(high_preview.needs_confirmation);
    assert_eq!(high_preview.risk, "high");
    assert!(
        high_preview
            .impact_warning
            .as_deref()
            .is_some_and(|w| w.contains("mixed_port") && w.contains("DNS"))
    );
    assert_eq!(
        backend.profiles.network_settings().unwrap().mixed_port,
        7897
    );
    assert!(!backend.profiles.network_settings().unwrap().dns_override);

    // High-risk WITH confirmed=true applies (undo_3).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                mixed_port: Some(7899),
                dns_override_enabled: Some(true),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let high_applied = rx.blocking_recv().unwrap().unwrap();
    assert!(high_applied.applied);
    assert_eq!(high_applied.current_settings.mixed_port, 7899);
    assert!(high_applied.current_settings.dns_override_enabled);
    assert_eq!(high_applied.snapshot_id.as_deref(), Some("undo_3"));

    // 4. Push 3 more changes (profile script = undo_4, global script = undo_5, merge = undo_6)
    // so total exceeds 5 -> FIFO evicts undo_1!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: active_id.as_str().into(),
            script: "function main(c){c['x-profile']=1;return c;}".into(),
            enabled: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap().snapshot_id.as_deref(),
        Some("undo_4")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetGlobalScript {
            auth: auth.clone(),
            script: "function main(c){c['x-global']=1;return c;}".into(),
            enabled: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap().snapshot_id.as_deref(),
        Some("undo_5")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergeApply {
            auth: auth.clone(),
            yaml: "tcp-concurrent: true\n".into(),
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().applied);

    // Bounded 5-snapshot ring buffer check!
    let snap = backend.mcp.snapshot();
    assert_eq!(
        backend.mcp.shared_state().undo_history_count(),
        snap.undo_history_count
    );
    assert_eq!(
        snap.undo_history_count,
        crate::domain::MAX_AI_UNDO_SNAPSHOTS
    );
    assert!(
        !snap
            .undo_history
            .iter()
            .any(|item| item.snapshot_id == "undo_1"),
        "undo_1 must have been FIFO-evicted"
    );

    // 5. Revert merge (undo_6), global script (undo_5), profile script (undo_4), network (undo_3).
    for expected_id in ["undo_6", "undo_5", "undo_4", "undo_3"] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::RevertLastChange {
                auth: auth.clone(),
                snapshot_id: None,
                reply: tx,
            },
        );
        let reverted = rx.blocking_recv().unwrap().unwrap();
        assert!(reverted.reverted);
        assert_eq!(reverted.snapshot_id, expected_id);
    }
    assert_eq!(backend.profiles.merge().steps.len(), 0);
    assert!(backend.profiles.script(None).unwrap().active.is_none());
    assert!(
        backend
            .profiles
            .script(Some(&active_id))
            .unwrap()
            .active
            .is_none()
    );
    assert_eq!(
        backend.profiles.network_settings().unwrap().mixed_port,
        7897
    );
    assert!(!backend.profiles.network_settings().unwrap().dns_override);
    assert_eq!(backend.mcp.shared_state().undo_history_count(), 1);

    assert_no_bak_files(&dir);
    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_previews_redact_top_level_authentication_and_add_rule_dry_run() {
    let (mut backend, dir) = super::tests::test_backend("mcp-preview-redact");
    let id = ProfileId::parse("auth_sub").unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: id.clone(),
            name: "Auth Profile".into(),
            yaml: "mixed-port: 7897\nauthentication:\n  - \"alice:TopSecretAuthPass99\"\nproxies:\n  - name: HK\n    type: ss\n    server: 1.2.3.4\n    port: 443\n    cipher: aes-128-gcm\n    password: ProxyNodeSecret77\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies:\n      - HK\nrules:\n  - MATCH,PROXY\n".into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&id).unwrap();

    // Put a merge rule containing an existing proxy with password so dry_run would leak if it returned raw next_merge_yaml.
    backend
        .profiles
        .set_merge_yaml(
            "prepend-proxies:\n  - name: PrivateMergeNode\n    type: ss\n    server: 9.9.9.9\n    port: 443\n    cipher: aes-128-gcm\n    password: MergeInlineSecret42\n",
        )
        .unwrap();

    let socket = unique_sock("mcp-preview-redact");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();

    // 1. verge_merge_preview removing top-level `authentication` MUST redact the removed `before` value!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergePreview {
            yaml: "authentication: []\n".into(),
            reply: tx,
        },
    );
    let preview = rx.blocking_recv().unwrap().unwrap();
    let preview_json = serde_json::to_string(&preview).unwrap();
    assert!(
        !preview_json.contains("TopSecretAuthPass99"),
        "top-level authentication removal leaked plaintext credentials: {preview_json}"
    );
    assert!(
        !preview_json.contains("alice:"),
        "top-level authentication removal leaked username: {preview_json}"
    );
    let auth_change = preview
        .changes
        .iter()
        .find(|change| change.key == "authentication")
        .expect("authentication key should appear in diff");
    assert_eq!(auth_change.change_kind, "modified");
    assert_eq!(auth_change.before.as_deref(), Some("[REDACTED]"));
    assert_eq!(auth_change.after.as_deref(), Some("[REDACTED]"));

    // 2. verge_add_rule(dry_run=true) MUST NOT return raw next_merge_yaml or leak MergeInlineSecret42!
    let dummy_auth = crate::mcp::state::AuthContext {
        client_id: None,
        client_name: "Static Bearer Token".into(),
        auth_kind: crate::domain::McpAuthKind::StaticToken,
        scopes: vec!["verge:read".into()],
        token_has_write: false,
        effective_write: false,
        global_access_mode: McpAccessMode::ReadOnly,
        token_sha256: String::new(),
        listener_generation: 0,
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::AddRule {
            auth: dummy_auth,
            rule: "DOMAIN-SUFFIX,example.org,DIRECT".into(),
            dry_run: true,
            reply: tx,
        },
    );
    let add_preview = rx.blocking_recv().unwrap().unwrap();
    let add_json = serde_json::to_string(&add_preview).unwrap();
    assert!(add_preview.dry_run);
    assert!(
        !add_json.contains("MergeInlineSecret42"),
        "verge_add_rule dry_run leaked secret from existing merge YAML: {add_json}"
    );
    assert!(
        !add_json.contains("ProxyNodeSecret77"),
        "verge_add_rule dry_run leaked secret from profile YAML: {add_json}"
    );
    assert!(
        !add_json.contains("next_merge_yaml"),
        "verge_add_rule dry_run must not expose raw next_merge_yaml field: {add_json}"
    );
    let diff = add_preview
        .preview_diff
        .expect("dry_run must include redacted preview_diff");
    assert!(diff.changed_keys.iter().any(|key| key == "rules"));

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_mcp_profile_switch_refresh_enforce_network_redline_and_live_revalidation() {
    let (mut backend, dir) = super::tests::test_backend("mcp-net-reval");
    let base_id = ProfileId::parse("base_sub").unwrap();
    let rogue_id = ProfileId::parse("rogue_sub").unwrap();
    let base_yaml = "mixed-port: 7897\ndns:\n  enable: true\n  nameserver:\n    - 223.5.5.5\nproxies:\n  - name: HK\n    type: ss\n    server: 1.2.3.4\n    port: 443\n    cipher: aes-128-gcm\n    password: p1\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies:\n      - HK\nrules:\n  - MATCH,PROXY\n";
    let rogue_dns_yaml = "mixed-port: 7897\ndns:\n  enable: true\n  nameserver:\n    - 8.8.8.8\nproxies:\n  - name: HK\n    type: ss\n    server: 1.2.3.4\n    port: 443\n    cipher: aes-128-gcm\n    password: p1\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies:\n      - HK\nrules:\n  - MATCH,PROXY\n";
    let safe_updated_yaml = "mixed-port: 7897\ndns:\n  enable: true\n  nameserver:\n    - 223.5.5.5\nproxies:\n  - name: HK\n    type: ss\n    server: 1.2.3.4\n    port: 443\n    cipher: aes-128-gcm\n    password: p2\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies:\n      - HK\nrules:\n  - DOMAIN-SUFFIX,github.com,PROXY\n  - MATCH,PROXY\n";

    backend
        .execute_profile(AppCommand::ImportProfile {
            id: base_id.clone(),
            name: "Base Profile".into(),
            yaml: base_yaml.into(),
            source: ProfileSource::Remote {
                url: "https://example.com/sub.yaml".into(),
            },
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: rogue_id.clone(),
            name: "Rogue DNS Profile".into(),
            yaml: rogue_dns_yaml.into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&base_id).unwrap();

    let socket = unique_sock("mcp-net-reval");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth_rw = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("live write auth");

    // 1. verge_switch_profile MUST reject switching to a profile that alters protected `dns` field!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SwitchProfile {
            auth: auth_rw.clone(),
            profile_id: Some(rogue_id.as_str().to_owned()),
            name: None,
            reply: tx,
        },
    );
    let switch_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(switch_err.code, ErrorCode::PermissionDenied);
    assert_eq!(backend.profiles.selected(), Some(&base_id));

    // 2. McpCommit::UpdateProfileYaml MUST reject fetched YAML that alters protected `dns` field!
    let (tx, rx) = tokio::sync::oneshot::channel();
    let expected_meta = backend.profiles.profile_instance_meta(&base_id);
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_rw.clone(),
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            expected_instance_meta: expected_meta,
            result: Ok(rogue_dns_yaml.into()),
            reply: tx,
        },
    );
    let refresh_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(refresh_err.code, ErrorCode::PermissionDenied);
    assert_eq!(backend.profiles.yaml(&base_id).unwrap(), base_yaml);

    // 3. Live revalidation on McpCommit: switching global mode to ReadOnly mid-flight MUST abort commit!
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let expected_meta = backend.profiles.profile_instance_meta(&base_id);
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_rw.clone(),
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            expected_instance_meta: expected_meta,
            result: Ok(safe_updated_yaml.into()),
            reply: tx,
        },
    );
    let ro_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(ro_err.code, ErrorCode::PermissionDenied);
    assert_eq!(backend.profiles.yaml(&base_id).unwrap(), base_yaml);

    // 4. Re-enable ReadWrite, then rotate static token mid-flight -> old auth MUST fail at commit!
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    backend
        .execute_profile(AppCommand::RotateMcpStaticToken)
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::SelectFastest {
            auth: auth_rw,
            group: "PROXY".into(),
            selected_proxy: "HK".into(),
            delay_ms: 42,
            retested: true,
            candidates_considered: 1,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // 5. Issue fresh auth, then change port (bumps listener_generation) -> old auth MUST fail at commit!
    let token2 = backend.mcp.snapshot().static_token.expect("rotated token");
    let auth_gen1 = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token2)
        .expect("fresh auth");
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let expected_meta = backend.profiles.profile_instance_meta(&base_id);
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_gen1,
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            expected_instance_meta: expected_meta,
            result: Ok(safe_updated_yaml.into()),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(backend.profiles.yaml(&base_id).unwrap(), base_yaml);

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn agent_ipc_cannot_read_tap_status_or_ui_token_and_mcp_errors_are_sanitized() {
    assert!(!super::is_agent_allowed(&UiRequest::Tap(
        crate::domain::TapCommand::GetStatus
    )));
    assert!(!super::is_agent_allowed(&UiRequest::Tap(
        crate::domain::TapCommand::Stop
    )));

    let (mut backend, dir) = super::tests::test_backend("agent-tap-block");
    let current_channel = crate::identity::AppChannel::current();
    backend.config.channel = current_channel;
    let socket = unique_sock("agent-tap-block");
    let (server, incoming) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();

    let mut agent_stream = IpcStream::connect(&socket).unwrap();
    agent_stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    frame::write_message(
        &mut agent_stream,
        &DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version: "test".into(),
            maintenance: false,
            channel: current_channel.id().into(),
            agent: true,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let IpcServerEvent::Connected {
        conn_id,
        protocol_version,
        maintenance,
        channel,
        agent,
        ..
    } = incoming.recv_timeout(Duration::from_secs(3)).unwrap()
    else {
        panic!("expected agent hello");
    };
    assert!(agent);
    handle_daemon_connected(
        &server,
        &mut backend,
        conn_id,
        protocol_version,
        maintenance,
        &channel,
        agent,
    );
    let welcome: ClientMessage = frame::read_message(&mut agent_stream).unwrap();
    assert!(matches!(welcome, ClientMessage::Welcome { .. }));

    let req_envelope = UiRequestEnvelope {
        request_id: 77,
        operation_id: 77,
        operation_index: 0,
        operation_len: 1,
        context: CommandContext {
            actor: CommandActor::Agent,
            approval: Some(CommandApproval {
                max_risk: crate::domain::CommandRisk::ReadOnly,
            }),
        },
        request: UiRequest::Tap(crate::domain::TapCommand::GetStatus),
    };
    frame::write_message(
        &mut agent_stream,
        &DaemonMessage::Request(Box::new(req_envelope)),
    )
    .unwrap();
    let IpcServerEvent::Request { conn_id, envelope } =
        incoming.recv_timeout(Duration::from_secs(3)).unwrap()
    else {
        panic!("expected agent Tap request");
    };
    let mut bus = CommandBus::default();
    let (tx, _rx) = mpsc::channel();
    let mut isolated_jobs = 0usize;
    handle_daemon_request(
        &mut backend,
        &server,
        &mut bus,
        &tx,
        conn_id,
        *envelope,
        &mut isolated_jobs,
    );

    let msg: ClientMessage = frame::read_message(&mut agent_stream).unwrap();
    let ClientMessage::Response(resp) = msg else {
        panic!("expected Response message, got {msg:?}");
    };
    match resp.response {
        UiResponse::Tap {
            result: Err(error), ..
        } => {
            assert_eq!(error.code, ErrorCode::PermissionDenied);
            assert!(!error.message.contains("ui_token"));
        }
        other => panic!("agent must be rejected for TapCommand::GetStatus, got {other:?}"),
    }

    // Verify MCP Tap error sanitization strips raw upstream bodies, tokens, and paths.
    let leaky = AppError::new(
        ErrorCode::CoreUnavailable,
        "tapd HTTP 502: Bearer sk-secret-token /private/path raw-upstream-body",
    );
    let sanitized = super::mcp::sanitize_tap_mcp_error(leaky);
    assert_eq!(sanitized.code, ErrorCode::CoreUnavailable);
    assert_eq!(sanitized.message, "MitM sidecar is unavailable");
    assert!(!sanitized.message.contains("sk-secret-token"));
    assert!(!sanitized.message.contains("/private/path"));

    let not_found = super::mcp::sanitize_tap_mcp_error(AppError::new(
        ErrorCode::NotFound,
        "tapd HTTP 404: flow /api/flows/999?token=xyz missing",
    ));
    assert_eq!(not_found.code, ErrorCode::NotFound);
    assert_eq!(not_found.message, "MitM captured flow not found");

    drop(agent_stream);
    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mcp_tap_scope_control_overrides_and_undo_roundtrip() {
    use crate::domain::RuleEntry;

    // 1. Overridden rule detection skips MitM-injected rules (including Direct mode IN-NAME return rule).
    let live_rules = vec![
        RuleEntry {
            kind: "IN-NAME".into(),
            payload: crate::tap::TAP_RETURN_LISTENER_NAME.into(),
            proxy: "DIRECT".into(),
            size: 0,
        },
        RuleEntry {
            kind: "AND".into(),
            payload: format!(
                "((NOT,((IN-NAME,{}))),(NETWORK,tcp),(DOMAIN,shop.example.com))",
                crate::tap::TAP_RETURN_LISTENER_NAME
            ),
            proxy: crate::tap::TAP_PROXY_NAME.into(),
            size: 0,
        },
        RuleEntry {
            kind: "DOMAIN-SUFFIX".into(),
            payload: "example.com".into(),
            proxy: "内网处理".into(),
            size: 0,
        },
        RuleEntry {
            kind: "PROCESS-NAME".into(),
            payload: "curl".into(),
            proxy: "DIRECT".into(),
            size: 0,
        },
    ];
    let overrides = super::mcp::find_tap_overridden_rules(
        &["shop.example.com".into()],
        &["curl".into()],
        &live_rules,
    );
    assert_eq!(overrides.len(), 2);
    assert_eq!(overrides[0].target, "shop.example.com");
    assert_eq!(overrides[0].rule, "DOMAIN-SUFFIX,example.com,内网处理");
    assert_eq!(overrides[1].target, "curl");
    assert_eq!(overrides[1].rule, "PROCESS-NAME,curl,DIRECT");

    // 2. Daemon MCP tasks: TapGetConfig, TapUpdateScope (incremental + Direct + all_http confirm + undo), TapControl confirm.
    let (mut backend, dir) = super::tests::test_backend("mcp-tap-scope-undo");
    seed_profile(&mut backend);
    let socket = unique_sock("mcp-tap-scope-undo");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let (event_tx, _event_rx) = mpsc::channel();
    let mut tray_state = tray::TrayState::new();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth_rw = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("live write auth");

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapGetConfig(tx),
    );
    let cfg0 = rx.blocking_recv().unwrap().unwrap();
    assert!(!cfg0.running);
    assert_eq!(cfg0.scope_mode, "targeted");
    assert_eq!(cfg0.upstream_mode, "mihomo_loopback");
    assert!(cfg0.loop_guard.contains("IN-NAME,verge-tap-return"));

    // Incremental domain add + switch to Direct executes directly and records undo snapshot.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateScope {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpTapUpdateScopeInput {
                add_domains: Some(vec!["shop.example.com".into()]),
                upstream_mode: Some("direct".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let updated = rx.blocking_recv().unwrap().unwrap();
    assert!(updated.applied && !updated.needs_confirmation);
    assert!(updated.snapshot_id.is_some());
    assert_eq!(updated.config.domains, vec!["shop.example.com".to_owned()]);
    assert_eq!(updated.config.upstream_mode, "direct");
    assert_eq!(
        updated.config.loop_guard,
        format!("IN-NAME,{},DIRECT", crate::tap::TAP_RETURN_LISTENER_NAME)
    );

    // Switching to all_http without confirmed=true returns confirmation prompt without mutating state.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateScope {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpTapUpdateScopeInput {
                scope_mode: Some("all_http".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let all_http_gate = rx.blocking_recv().unwrap().unwrap();
    assert!(!all_http_gate.applied && all_http_gate.needs_confirmation);
    assert_eq!(
        backend.settings.get().tap.scope_mode,
        crate::tap::TapScopeMode::Targeted
    );

    // RevertLastChange restores previous TapCaptureConfig cleanly.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert_eq!(reverted.change_kind, "tap_capture_config");
    assert!(backend.settings.get().tap.domains.is_empty());
    assert_eq!(
        backend.settings.get().tap.upstream_mode,
        crate::tap::TapUpstreamMode::MihomoLoopback
    );

    // Reverting a change that narrowed AllHttp -> Targeted must be blocked instead of silently re-enabling AllHttp.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateScope {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpTapUpdateScopeInput {
                scope_mode: Some("all_http".into()),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let enabled_all_http = rx.blocking_recv().unwrap().unwrap();
    assert!(enabled_all_http.applied);
    assert_eq!(
        backend.settings.get().tap.scope_mode,
        crate::tap::TapScopeMode::AllHttp
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateScope {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpTapUpdateScopeInput {
                scope_mode: Some("targeted".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let narrowed = rx.blocking_recv().unwrap().unwrap();
    assert!(narrowed.applied);
    assert_eq!(
        backend.settings.get().tap.scope_mode,
        crate::tap::TapScopeMode::Targeted
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let blocked_revert = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(blocked_revert.code, ErrorCode::Conflict);
    assert!(blocked_revert.message.contains("all_http"));
    assert_eq!(
        backend.settings.get().tap.scope_mode,
        crate::tap::TapScopeMode::Targeted
    );

    // TapControl start/stop require confirmation.
    for action in ["start", "stop"] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::TapControl {
                auth: auth_rw.clone(),
                args: crate::mcp::backend::TapControlArgs {
                    action: action.into(),
                    ..Default::default()
                },
                reply: tx,
            },
        );
        let gate = rx.blocking_recv().unwrap().unwrap();
        assert!(!gate.applied && gate.needs_confirmation);
        assert_eq!(gate.action, action);
    }

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tap_rules_work_offline_for_gui_ipc_and_mcp_with_undo() {
    assert!(!super::is_agent_allowed(&UiRequest::Tap(
        crate::domain::TapCommand::GetRules
    )));
    assert!(!super::is_agent_allowed(&UiRequest::Tap(
        crate::domain::TapCommand::UpdateRules {
            ruleset: crate::domain::TapRuleset::default(),
        }
    )));

    let (mut backend, dir) = super::tests::test_backend("tap-rules-offline");
    let socket = unique_sock("tap-rules-offline");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = super::tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth_rw = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("live write auth");

    // 0. Daemon advertises TAP_MITM_V1 capability under IPC v13 (offline rules are native in v13).
    assert_eq!(crate::ipc::protocol::PROTOCOL_VERSION, 13);
    assert!(
        backend
            .initial_snapshot()
            .capabilities
            .iter()
            .any(|cap| cap == crate::ipc::protocol::TAP_MITM_V1)
    );

    // 1. Daemon TapCommand::GetRules returns default empty ruleset when stopped and missing.
    let initial = backend
        .execute_tap(crate::domain::TapCommand::GetRules)
        .expect("offline GetRules should succeed");
    assert_eq!(
        initial,
        crate::domain::TapCommandOutput::Rules(crate::domain::TapRuleset::default())
    );

    // 2. Daemon TapCommand::UpdateRules validates and persists offline to <tap_data_dir>/rules.json.
    let updated_ruleset = crate::domain::TapRuleset {
        groups: vec![crate::tap::TapRuleGroup {
            id: "grp-1".into(),
            name: "Offline Group".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-offline=1".into(),
        }],
        values: std::collections::BTreeMap::from([("v1".into(), "hello".into())]),
        breakpoints: vec![crate::tap::TapBreakpointRule {
            id: "bp-1".into(),
            pattern: "*/v1/pay".into(),
            stage: "request".into(),
            enabled: true,
        }],
    };
    let saved = backend
        .execute_tap(crate::domain::TapCommand::UpdateRules {
            ruleset: updated_ruleset.clone(),
        })
        .expect("offline UpdateRules should succeed");
    assert_eq!(
        saved,
        crate::domain::TapCommandOutput::Rules(updated_ruleset.clone())
    );

    let rules_path = crate::config::DataPaths::new(&dir).tap_rules_file();
    assert!(
        rules_path.is_file(),
        "rules.json should be persisted offline"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&rules_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let reloaded = backend
        .execute_tap(crate::domain::TapCommand::GetRules)
        .expect("offline reload should succeed");
    assert_eq!(
        reloaded,
        crate::domain::TapCommandOutput::Rules(updated_ruleset.clone())
    );

    // 3. Invalid ruleset is rejected without clobbering persisted rules.json.
    let bad_err = backend
        .execute_tap(crate::domain::TapCommand::UpdateRules {
            ruleset: crate::domain::TapRuleset {
                groups: vec![crate::tap::TapRuleGroup {
                    id: "bad".into(),
                    name: "Broken".into(),
                    enabled: true,
                    source: "api.example.com resBody://\"unterminated".into(),
                }],
                ..Default::default()
            },
        })
        .expect_err("unterminated quote must be rejected offline");
    assert_eq!(bad_err.code, ErrorCode::InvalidInput);
    assert_eq!(
        backend
            .execute_tap(crate::domain::TapCommand::GetRules)
            .unwrap(),
        crate::domain::TapCommandOutput::Rules(updated_ruleset.clone())
    );

    // 4. MCP tap_get_rules, tap_update_rules, and revert_last_change all work offline.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapGetRules(tx),
    );
    let mcp_read = rx
        .blocking_recv()
        .unwrap()
        .expect("MCP TapGetRules offline");
    assert_eq!(mcp_read.groups.len(), 1);
    assert_eq!(mcp_read.groups[0].id, "grp-1");
    assert_eq!(mcp_read.breakpoints.len(), 1);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateRules {
            auth: auth_rw.clone(),
            input: crate::mcp::backend::McpTapUpdateRulesInput {
                groups: vec![crate::mcp::backend::McpTapRuleGroup {
                    id: "grp-2".into(),
                    name: "MCP Group".into(),
                    enabled: true,
                    source: "mcp.example.com statusCode://201".into(),
                }],
                values: None,
                breakpoints: None,
            },
            reply: tx,
        },
    );
    let mcp_updated = rx
        .blocking_recv()
        .unwrap()
        .expect("MCP TapUpdateRules offline");
    assert!(mcp_updated.applied);
    assert_eq!(mcp_updated.ruleset.groups.len(), 1);
    assert_eq!(mcp_updated.ruleset.groups[0].id, "grp-2");
    assert_eq!(
        mcp_updated.ruleset.values.get("v1").map(String::as_str),
        Some("hello")
    );
    assert_eq!(mcp_updated.ruleset.breakpoints.len(), 1);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth_rw,
            snapshot_id: mcp_updated.snapshot_id,
            reply: tx,
        },
    );
    let reverted = rx
        .blocking_recv()
        .unwrap()
        .expect("MCP revert TapRuleset offline");
    assert!(reverted.reverted);
    assert_eq!(
        backend
            .execute_tap(crate::domain::TapCommand::GetRules)
            .unwrap(),
        crate::domain::TapCommandOutput::Rules(updated_ruleset)
    );

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mcp_merge_and_pin_undo_restore_enabled_override_and_detect_toggle_conflicts() {
    let (mut backend, dir) = super::tests::test_backend("mcp-merge-toggle-undo");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let id = ProfileId::parse("daily").unwrap();
    backend
        .execute_profile(AppCommand::ImportProfile {
            id: id.clone(),
            name: "Daily".into(),
            yaml: "mixed-port: 7897\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,PROXY\n".into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
        })
        .unwrap();
    backend.profiles.select(&id).unwrap();

    // Seed non-empty disabled Global Merge and Profile Merge drafts.
    let initial_global = "prepend-rules:\n  - DOMAIN,disabled-global.example,DIRECT\n";
    let initial_profile = "prepend-rules:\n  - DOMAIN,disabled-profile.example,DIRECT\n";
    backend.profiles.set_merge_yaml(initial_global).unwrap();
    backend.profiles.set_merge_enabled(false).unwrap();
    backend
        .profiles
        .set_profile_merge_yaml(&id, initial_profile)
        .unwrap();
    backend
        .profiles
        .set_profile_merge_enabled(&id, false)
        .unwrap();

    let socket = unique_sock("mcp-merge-toggle-undo");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend
        .mcp
        .snapshot()
        .static_token
        .expect("static token enabled");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("valid write auth");

    // 1. verge_get_global_layers exposes global_merge_enabled == false alongside draft YAML.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let layers = rx.blocking_recv().unwrap().unwrap();
    assert!(!layers.global_merge_enabled);
    assert!(layers.merge_yaml.contains("disabled-global.example"));

    // 2. verge_merge_apply auto-enables Global Merge, and verge_revert_last_change restores BOTH YAML and Off state.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergeApply {
            auth: auth.clone(),
            yaml: "prepend-rules:\n  - DOMAIN,ai-global.example,DIRECT\n".into(),
            reply: tx,
        },
    );
    let applied = rx.blocking_recv().unwrap().unwrap();
    assert!(applied.applied);
    assert!(backend.profiles.global_merge_enabled());

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert!(!backend.profiles.global_merge_enabled());
    assert_eq!(
        backend.profiles.global_merge_enabled_override(),
        Some(false)
    );
    assert!(
        backend
            .profiles
            .merge_yaml()
            .unwrap()
            .contains("disabled-global.example")
    );

    // 3. External toggle after verge_merge_apply must be detected as a Conflict by fingerprint.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergeApply {
            auth: auth.clone(),
            yaml: "prepend-rules:\n  - DOMAIN,ai-global-2.example,DIRECT\n".into(),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    backend
        .execute_profile(AppCommand::SetMergeEnabled { enabled: false })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let conflict = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(conflict.code, ErrorCode::Conflict);

    // 4. v0.2.0 invariant: verge_add_rule over a disabled Profile Pipeline writes verge-pinned-routes
    // WITHOUT flipping pipeline_enabled to true (and returns pipeline_disabled: true); revert restores prior YAML and Off.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::AddRule {
            auth: auth.clone(),
            rule: "DOMAIN,ai-pin.example,DIRECT".into(),
            dry_run: false,
            reply: tx,
        },
    );
    let add_out = rx.blocking_recv().unwrap().unwrap();
    assert!(add_out.pipeline_disabled);
    assert!(!backend.profiles.profile_merge_enabled(&id));

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let pin_reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(pin_reverted.reverted);
    assert!(!backend.profiles.profile_merge_enabled(&id));
    assert_eq!(
        backend.profiles.profile_merge_enabled_override(&id),
        Some(false)
    );
    assert!(
        backend
            .profiles
            .profile_merge_yaml(&id)
            .unwrap()
            .contains("disabled-profile.example")
    );
    assert!(
        !backend
            .profiles
            .profile_merge_yaml(&id)
            .unwrap()
            .contains("ai-pin.example")
    );

    // 5. External profile merge toggle after verge_add_rule triggers Conflict on revert.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::AddRule {
            auth: auth.clone(),
            rule: "DOMAIN,ai-pin-2.example,DIRECT".into(),
            dry_run: false,
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    backend
        .execute_profile(AppCommand::SetProfileMergeEnabled {
            id: id.clone(),
            enabled: true,
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: None,
            reply: tx,
        },
    );
    let pin_conflict = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(pin_conflict.code, ErrorCode::Conflict);

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mcp_pipeline_tools_e2e_redaction_cas_allowlist_undo_and_phase1_invariants() {
    use crate::config::pipeline::{AGENT_ALLOWED_PIPELINE_KEYS, PINNED_ROUTES_STEP_ID};

    // Phase 1 protocol, transfer, and 12-key allowlist invariants.
    assert_eq!(crate::ipc::protocol::PROTOCOL_VERSION, 13);
    assert_eq!(crate::config::TRANSFER_FILE_VERSION, 3);
    assert_eq!(AGENT_ALLOWED_PIPELINE_KEYS.len(), 12);
    assert!(!AGENT_ALLOWED_PIPELINE_KEYS.contains(&"global-client-fingerprint"));

    let (mut backend, dir) = super::tests::test_backend("mcp-pipeline-e2e");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let paths = crate::config::DataPaths::new(&dir);
    let id = ProfileId::parse("daily").unwrap();
    backend
        .profiles
        .import(
            Profile::new(
                id.clone(),
                "Daily",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            r#"mode: rule
mixed-port: 7890
proxies:
  - name: Base-SS
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-256-gcm
    password: BASE_PROXY_SECRET_001
proxy-groups:
  - name: PROXY
    type: select
    proxies:
      - Base-SS
      - DIRECT
rules:
  - DOMAIN,source.example,PROXY
  - MATCH,PROXY
"#,
        )
        .unwrap();
    backend.profiles.select(&id).unwrap();

    // Seed a profile pipeline with a raw-yaml step containing secret comments AND credentials,
    // plus a user-authored op: js step.
    let initial_pipeline = r#"version: 1
steps:
  - id: stp-raw
    name: User Raw YAML
    enabled: true
    op: raw-yaml
    with:
      yaml: |
        # SECRET_IN_COMMENT=ghp_never_leak_this_999
        proxies:
          - name: Custom-SS
            type: ss
            server: 198.51.100.2
            port: 8388
            cipher: aes-256-gcm
            password: RAW_YAML_SECRET_PASSWORD_777
        rules:
          - DOMAIN,raw.example,DIRECT
  - id: stp-user-js
    name: User JS
    enabled: true
    op: js
    with:
      code: |
        function main(config) {
          return config;
        }
"#;
    backend
        .profiles
        .set_profile_merge_yaml(&id, initial_pipeline)
        .unwrap();

    // Acceptance Criterion 1a: disk file preserves `# comments` 100% verbatim across save -> reload -> compile.
    let disk_yaml = fs::read_to_string(paths.profile_pipeline_file(id.as_str())).unwrap();
    assert_eq!(disk_yaml, initial_pipeline);
    assert!(disk_yaml.contains("# SECRET_IN_COMMENT=ghp_never_leak_this_999"));
    let reopened = crate::config::FileProfileStore::open(&dir).unwrap();
    assert_eq!(reopened.profile_merge_yaml(&id).unwrap(), initial_pipeline);
    let compiled_check = reopened.merged_yaml(&id).unwrap();
    assert!(compiled_check.contains("DOMAIN,raw.example,DIRECT"));

    let socket = unique_sock("mcp-pipeline-e2e");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. verge_pipeline_get returns comment-stripped, credential-redacted semantic view + revision.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineGet {
            scope: "profile".into(),
            profile_id: Some(id.as_str().into()),
            reply: tx,
        },
    );
    let got = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(got.scope, "profile");
    assert_eq!(got.profile_id.as_deref(), Some("daily"));
    assert!(got.enabled);
    assert_eq!(got.step_count, 2);
    let got_json = serde_json::to_string(&got).unwrap();
    assert!(
        !got_json.contains("SECRET_IN_COMMENT")
            && !got_json.contains("ghp_never_leak_this_999")
            && !got_json.contains("RAW_YAML_SECRET_PASSWORD_777")
            && !got_json.contains("function main(config)"),
        "verge_pipeline_get leaked comments, secrets, or raw JS: {got_json}"
    );
    assert!(got_json.contains("[REDACTED]"));
    assert!(got_json.contains("[REDACTED JS:"));
    let rev1 = got.revision;

    // 2. verge_pipeline_upsert_step enforces CAS expected_revision, 12-key allowlist,
    //    verge-pinned-routes op guard, and protected network fields.
    // 2a. Stale revision -> Conflict.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step: serde_json::json!({
                "id": "stp-rules",
                "name": "Extra Rules",
                "enabled": true,
                "op": "prepend-rules",
                "with": { "rules": ["DOMAIN,extra.example,DIRECT"] }
            }),
            position: None,
            expected_revision: Some("wrong-revision".into()),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    // 2b. Reserved `verge-pinned-routes` with wrong op -> InvalidInput.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step: serde_json::json!({
                "id": PINNED_ROUTES_STEP_ID,
                "name": "Bad Pinned",
                "enabled": true,
                "op": "append-rules",
                "with": { "rules": ["DOMAIN,bad.example,DIRECT"] }
            }),
            position: None,
            expected_revision: Some(rev1.clone()),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // 2c. Deprecated `global-client-fingerprint` and restricted `mixed-port` -> PermissionDenied.
    for restricted_yaml in [
        "global-client-fingerprint: chrome\n",
        "mixed-port: 9999\n",
        "dns:\n  enable: true\n",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::PipelineUpsertStep {
                auth: auth.clone(),
                scope: "profile".into(),
                profile_id: Some("daily".into()),
                step: serde_json::json!({
                    "id": "stp-bad-raw",
                    "name": "Restricted",
                    "enabled": true,
                    "op": "raw-yaml",
                    "with": { "yaml": restricted_yaml }
                }),
                position: None,
                expected_revision: Some(rev1.clone()),
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::PermissionDenied,
            "must reject restricted key in {restricted_yaml}"
        );
    }

    // 2d. Valid upsert succeeds, preserves untouched raw-yaml comments on disk, and records UndoRing v2.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step: serde_json::json!({
                "id": "stp-rules",
                "name": "Extra Rules",
                "enabled": true,
                "op": "prepend-rules",
                "with": { "rules": ["DOMAIN,extra.example,DIRECT"] }
            }),
            position: None,
            expected_revision: Some(rev1.clone()),
            reply: tx,
        },
    );
    let upserted = rx.blocking_recv().unwrap().unwrap();
    assert!(upserted.applied);
    assert_eq!(upserted.action, "inserted");
    assert_eq!(upserted.step_count, 3);
    assert!(upserted.undo_snapshot_id.is_some());
    assert_ne!(upserted.revision, rev1);
    let disk_after_upsert = fs::read_to_string(paths.profile_pipeline_file(id.as_str())).unwrap();
    assert!(
        disk_after_upsert.contains("# SECRET_IN_COMMENT=ghp_never_leak_this_999"),
        "upserting another step must preserve # comments in untouched raw-yaml steps"
    );

    // Moving a JS step is allowed and advances the revision.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineReorder {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step_ids: vec!["stp-rules".into(), "stp-raw".into(), "stp-user-js".into()],
            expected_revision: Some(upserted.revision),
            reply: tx,
        },
    );
    let moved = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(moved.pipeline["steps"][2]["id"], "stp-user-js");

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step: serde_json::json!({
                "id": "stp-rules-2",
                "name": "Extra Rules",
                "enabled": true,
                "op": "append-rules",
                "with": { "rules": ["DOMAIN,extra.example,DIRECT"] }
            }),
            position: None,
            expected_revision: Some(moved.revision),
            reply: tx,
        },
    );
    let rev2b = rx.blocking_recv().unwrap().unwrap().revision;

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineReorder {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step_ids: vec![
                "stp-raw".into(),
                "stp-user-js".into(),
                "stp-rules-2".into(),
                "stp-rules".into(),
            ],
            expected_revision: Some(rev2b),
            reply: tx,
        },
    );
    let reordered = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(reordered.action, "reordered");
    assert_eq!(reordered.pipeline["steps"][1]["id"], "stp-user-js");
    assert_eq!(reordered.pipeline["steps"][2]["id"], "stp-rules-2");
    assert_eq!(reordered.pipeline["steps"][3]["id"], "stp-rules");

    // 4. verge_pipeline_preview returns comment-stripped redacted diff & pipeline without touching disk!
    let disk_before_preview = fs::read_to_string(paths.profile_pipeline_file(id.as_str())).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelinePreview {
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            pipeline_yaml: Some(
                "version: 1\nsteps:\n  - id: stp-preview\n    name: Preview\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        # PREVIEW_COMMENT_SECRET=leak_check_456\n        tcp-concurrent: true\n        proxies:\n          - name: Preview-Node\n            type: ss\n            server: 198.51.100.9\n            port: 8388\n            cipher: aes-256-gcm\n            password: PREVIEW_SECRET_PW_888\n"
                    .into(),
            ),
            steps: None,
            reply: tx,
        },
    );
    let preview = rx.blocking_recv().unwrap().unwrap();
    let preview_json = serde_json::to_string(&preview).unwrap();
    assert!(
        !preview_json.contains("PREVIEW_COMMENT_SECRET")
            && !preview_json.contains("leak_check_456")
            && !preview_json.contains("PREVIEW_SECRET_PW_888")
            && !preview_json.contains("BASE_PROXY_SECRET_001"),
        "verge_pipeline_preview leaked comment or secret: {preview_json}"
    );
    assert!(preview.mihomo_valid);
    assert!(preview.changed_keys.contains(&"tcp-concurrent".to_owned()));
    assert_eq!(
        fs::read_to_string(paths.profile_pipeline_file(id.as_str())).unwrap(),
        disk_before_preview,
        "verge_pipeline_preview must never modify disk"
    );

    // 5. verge_pipeline_remove_step removes stp-rules and UndoRing v2 reverts cleanly.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineRemoveStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some("daily".into()),
            step_id: "stp-rules".into(),
            expected_revision: Some(reordered.revision),
            reply: tx,
        },
    );
    let removed = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(removed.action, "removed");
    assert_eq!(removed.step_count, 3);

    // Undo the removal via UndoRing v2 -> stp-rules comes back!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert_eq!(backend.profiles.profile_merge_draft(&id).steps.len(), 4);

    // Acceptance Criterion 3: runtime/ is 0700 on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        paths.ensure_private_runtime_dir().unwrap();
        let mode = fs::metadata(paths.runtime_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn mcp_script_undo_restores_previously_disabled_published_script_and_draft_state() {
    let (mut backend, dir) = super::tests::test_backend("mcp-script-undo-disabled-published");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let profile_id = ProfileId::parse("daily").unwrap();
    backend
        .profiles
        .import(
            Profile::new(
                profile_id.clone(),
                "Daily",
                crate::domain::ProfileSource::Local,
                crate::domain::UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            "mode: rule\nrules:\n  - MATCH,DIRECT\n",
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    // Seed an existing published script v1 that is currently DISABLED, plus an unpublished draft.
    let v1_published = "function main(c){ c.tag = 'v1-published'; return c; }";
    let v1_draft = "function main(c){ c.tag = 'v1-draft'; return c; }";
    let saved = backend
        .profiles
        .save_draft(Some(&profile_id), v1_published)
        .unwrap();
    let _ = backend
        .profiles
        .publish_draft(Some(&profile_id), &saved.revision)
        .unwrap();
    backend
        .profiles
        .set_script_enabled(Some(&profile_id), false)
        .unwrap();
    let _ = backend
        .profiles
        .save_draft(Some(&profile_id), v1_draft)
        .unwrap();
    assert!(!backend.profiles.script_enabled(Some(&profile_id)).unwrap());

    let socket = unique_sock("mcp-script-undo-disabled-published");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.expect("static token");
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .expect("auth");

    // MCP overwrites & enables a new script v2.
    let v2_script = "function main(c){ c.tag = 'v2-enabled'; return c; }";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetProfileScript {
            auth: auth.clone(),
            profile_id: profile_id.as_str().into(),
            script: v2_script.into(),
            enabled: true,
            reply: tx,
        },
    );
    let set_out = rx.blocking_recv().unwrap().unwrap();
    let snapshot_id = set_out.snapshot_id.expect("undo snapshot id");
    assert!(backend.profiles.script_enabled(Some(&profile_id)).unwrap());
    assert_eq!(
        backend
            .profiles
            .load_script_state(Some(&profile_id))
            .unwrap()
            .published
            .as_deref(),
        Some(v2_script)
    );

    // Undo MUST restore exact (published = v1_published, draft = v1_draft, enabled = false).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: Some(snapshot_id),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();

    assert!(!backend.profiles.script_enabled(Some(&profile_id)).unwrap());
    let restored = backend
        .profiles
        .load_script_state(Some(&profile_id))
        .unwrap();
    assert_eq!(restored.published.as_deref(), Some(v1_published));
    assert_eq!(restored.draft.as_deref(), Some(v1_draft));
}

#[test]
fn phase2_node_pool_mcp_end_to_end_password_rotation_delete_guard_hide_and_undo() {
    let (mut backend, dir) = super::tests::test_backend("p2-node-pool-e2e");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let profile_id = ProfileId::parse("sub_main").unwrap();
    let base_yaml = r#"mixed-port: 7897
proxies:
  - name: JP-Relay
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: sub-relay-secret-xyz
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - JP-Relay
      - DIRECT
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Main Sub".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            base_yaml,
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let socket = unique_sock("p2-node-pool-e2e");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. Create a manual residential SOCKS5 node via URI.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: None,
                tags: Some(vec!["residential".into(), "us".into()]),
                uri: Some(
                    "socks5://alice:pass-v1-secret@104.28.41.91:1080?udp=true#US%20Home".into(),
                ),
                yaml: None,
                proxy: None,
                expected_revision: Some(0),
            },
            reply: tx,
        },
    );
    let created = rx.blocking_recv().unwrap().unwrap();
    assert!(created.created);
    assert!(crate::config::is_valid_node_id(&created.node_id));
    assert_eq!(created.revision, 1);
    let node_id = created.node_id.clone();
    let created_fp = created.node["content_fp"].as_str().unwrap().to_owned();
    assert_eq!(created.node["effective_name"], "US Home");
    assert_eq!(created.node["proxy"]["password"], "[REDACTED]");
    assert!(
        !serde_json::to_string(&created)
            .unwrap()
            .contains("pass-v1-secret")
    );

    // 2. Reference the manual node from the profile pipeline, then DISABLE that pipeline.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            step: serde_json::json!({
                "id": "stp-us-home",
                "name": "Inject US Home via JP Relay",
                "enabled": true,
                "op": "proxy-node",
                "with": {
                    "target": { "node-id": node_id },
                    "dialer": "JP-Relay",
                    "groups": ["Proxy"],
                    "position": "prepend"
                }
            }),
            position: None,
            expected_revision: None,
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();

    backend
        .profiles
        .set_profile_merge_enabled(&profile_id, false)
        .unwrap();
    assert!(!backend.profiles.profile_merge_enabled(&profile_id));

    // 3. Delete reference guard MUST block deletion even when the referencing pipeline is DISABLED!
    let direct_err = backend
        .profiles
        .delete_manual_node(&node_id, None)
        .unwrap_err();
    assert_eq!(direct_err.code, ErrorCode::Conflict);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: node_id.clone(),
            expected_revision: Some(1),
            confirmed: true,
            reply: tx,
        },
    );
    let blocked = rx.blocking_recv().unwrap().unwrap();
    assert!(!blocked.deleted);
    assert!(blocked.blocked_by_references);
    assert_eq!(blocked.references.len(), 1);
    assert_eq!(blocked.references[0].scope, "profile:sub_main");
    assert!(!blocked.references[0].pipeline_enabled);
    assert_eq!(blocked.references[0].step_id, "stp-us-home");
    assert!(
        blocked
            .suggested_action
            .as_deref()
            .unwrap_or_default()
            .contains("verge_node_set_hidden")
    );

    // 4. Re-enable pipeline, verify compilation uses pass-v1, then rotate password preserving node_id & display_name.
    backend
        .profiles
        .set_profile_merge_enabled(&profile_id, true)
        .unwrap();
    let compiled_v1 = backend.profiles.merged_yaml(&profile_id).unwrap();
    assert!(compiled_v1.contains("US Home"));
    assert!(compiled_v1.contains("pass-v1-secret"));
    assert!(compiled_v1.contains("dialer-proxy: JP-Relay"));

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: None,
                tags: None,
                uri: Some("socks5://alice:pass-v2-rotated@104.28.41.91:1080?udp=true".into()),
                yaml: None,
                proxy: None,
                expected_revision: Some(1),
            },
            reply: tx,
        },
    );
    let rotated = rx.blocking_recv().unwrap().unwrap();
    assert!(!rotated.created);
    assert_eq!(rotated.node_id, node_id);
    assert_eq!(rotated.revision, 2);
    assert_eq!(rotated.node["effective_name"], "US Home");
    let rotated_fp = rotated.node["content_fp"].as_str().unwrap().to_owned();
    assert_ne!(created_fp, rotated_fp);
    assert!(
        !serde_json::to_string(&rotated)
            .unwrap()
            .contains("pass-v2-rotated")
    );

    let compiled_v2 = backend.profiles.merged_yaml(&profile_id).unwrap();
    assert!(compiled_v2.contains("pass-v2-rotated"));
    assert!(!compiled_v2.contains("pass-v1-secret"));

    // 5. Destination-bound placeholder restore on NodeUpsert: same destination succeeds, changed server fails closed.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: None,
                tags: None,
                uri: None,
                yaml: None,
                proxy: Some(serde_json::json!({
                    "type": "socks5",
                    "server": "104.28.41.91",
                    "port": 1080,
                    "username": "alice",
                    "password": "[REDACTED]",
                    "udp": false
                })),
                expected_revision: Some(2),
            },
            reply: tx,
        },
    );
    let restored_ok = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(restored_ok.revision, 3);
    assert_eq!(
        backend.profiles.nodes().get(&node_id).unwrap().proxy["password"].as_str(),
        Some("pass-v2-rotated")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: None,
                tags: None,
                uri: None,
                yaml: None,
                proxy: Some(serde_json::json!({
                    "type": "socks5",
                    "server": "evil.attacker.invalid",
                    "port": 1080,
                    "username": "alice",
                    "password": "[REDACTED]"
                })),
                expected_revision: Some(3),
            },
            reply: tx,
        },
    );
    let exfil_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(exfil_err.code, ErrorCode::ValidationFailed);

    // 6. List unified nodes (manual + subscription), verify redaction, hide both, and verify filtering + undo.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "all".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let list_all = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(list_all.total_count, 2);
    let list_json = serde_json::to_string(&list_all).unwrap();
    assert!(!list_json.contains("pass-v2-rotated"));
    assert!(!list_json.contains("sub-relay-secret-xyz"));
    let sub_node = list_all
        .nodes
        .iter()
        .find(|n| n.origin == "subscription")
        .expect("subscription node");
    let sub_ref = sub_node.node_ref.clone();
    assert_eq!(
        sub_ref,
        format!("sub:sub_main:{}", sub_node.node_id.as_ref().unwrap())
    );
    assert!(sub_node.read_only);

    // Hide manual node + subscription node_ref.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeSetHidden {
            auth: auth.clone(),
            node_id: Some(node_id.clone()),
            node_ref: None,
            hidden: true,
            expected_revision: Some(3),
            reply: tx,
        },
    );
    let hide_manual = rx.blocking_recv().unwrap().unwrap();
    assert!(hide_manual.changed);
    assert_eq!(hide_manual.revision, 4);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeSetHidden {
            auth: auth.clone(),
            node_id: None,
            node_ref: Some(sub_ref.clone()),
            hidden: true,
            expected_revision: Some(4),
            reply: tx,
        },
    );
    let hide_sub = rx.blocking_recv().unwrap().unwrap();
    assert!(hide_sub.changed);
    let hide_sub_undo = hide_sub.undo_snapshot_id.expect("undo id");

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "all".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let filtered = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(filtered.total_count, 0);
    assert_eq!(filtered.hidden_filtered_count, 2);

    // Undo hiding the subscription node via UndoRing v2.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: Some(hide_sub_undo),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    assert!(!backend.profiles.nodes().is_ref_hidden(&sub_ref));

    // 7. Remove pipeline reference -> NodeDelete soft-confirms first, then deletes, then Undo restores it!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineRemoveStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            step_id: "stp-us-home".into(),
            expected_revision: None,
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: node_id.clone(),
            expected_revision: None,
            confirmed: false,
            reply: tx,
        },
    );
    let preview_del = rx.blocking_recv().unwrap().unwrap();
    assert!(!preview_del.deleted);
    assert!(preview_del.needs_confirmation);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: node_id.clone(),
            expected_revision: None,
            confirmed: true,
            reply: tx,
        },
    );
    let deleted = rx.blocking_recv().unwrap().unwrap();
    assert!(deleted.deleted);
    assert!(backend.profiles.nodes().get(&node_id).is_none());
    let del_undo = deleted.undo_snapshot_id.expect("delete undo id");

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: Some(del_undo),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    assert!(backend.profiles.nodes().get(&node_id).is_some());
}

#[test]
fn phase2_pipeline_nine_ops_targets_cycles_chain_provider_and_mcp_redaction() {
    let (mut backend, dir) = super::tests::test_backend("p2-nine-ops-e2e");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let profile_id = ProfileId::parse("chain_sub").unwrap();
    let base_yaml = r#"mixed-port: 7897
proxies:
  - name: Entry-JP
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: entry-secret
  - name: Static-US
    type: socks5
    server: 198.51.100.2
    port: 1080
    username: static_u
    password: static-password-01
proxy-providers:
  hk-provider:
    type: file
    path: ./hk.yaml
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - Entry-JP
      - Static-US
      - DIRECT
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Chain Sub".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 200,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            base_yaml,
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    // Create a manual node for target.node-id.
    let imported =
        crate::config::parse_proxy_uri("socks5://pool_u:pool-secret-1@203.0.113.50:1080#Pool-Exit")
            .unwrap();
    let pool_node = backend
        .profiles
        .upsert_manual_node(imported.into(), None, 200)
        .unwrap();

    // Pipeline exercising all 4 `proxy-node` targets + `chain-provider`.
    let pipeline_yaml = format!(
        r#"version: 1
steps:
  - id: stp-node-id
    name: Pool Node Target
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: '{node_id}'
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-static-proxy
    name: Static Proxy Target
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: Static-US
      dialer: Entry-JP
  - id: stp-inline
    name: Inline Target
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 203.0.113.51
          port: 1081
          username: inl_u
          password: inline-super-secret
      alias: Inline-Exit
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-uri
    name: URI Target
    enabled: true
    op: proxy-node
    with:
      target:
        uri: "socks5://uri_u:uri-super-secret@203.0.113.52:1082#URI-Exit"
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-chain-prov
    name: Chain HK Provider
    enabled: true
    op: chain-provider
    with:
      provider: hk-provider
      dialer: Entry-JP
      override-expr: "name contains 'IEPL'"
"#,
        node_id = pool_node.node_id
    );

    backend
        .profiles
        .set_profile_merge_yaml(&profile_id, &pipeline_yaml)
        .unwrap();

    let effective = backend.profiles.effective_value(&profile_id).unwrap();
    let proxies = effective["proxies"].as_sequence().unwrap();
    let find_proxy = |name: &str| {
        proxies
            .iter()
            .find(|p| p["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("missing proxy {name}"))
    };
    assert_eq!(
        find_proxy("Pool-Exit")["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );
    assert_eq!(
        find_proxy("Pool-Exit")["password"].as_str(),
        Some("pool-secret-1")
    );
    assert_eq!(
        find_proxy("Static-US")["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );
    assert_eq!(
        find_proxy("Inline-Exit")["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );
    assert_eq!(
        find_proxy("Inline-Exit")["password"].as_str(),
        Some("inline-super-secret")
    );
    assert_eq!(
        find_proxy("URI-Exit")["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );
    assert_eq!(
        find_proxy("URI-Exit")["password"].as_str(),
        Some("uri-super-secret")
    );

    assert_eq!(
        effective["proxy-providers"]["hk-provider"]["override"]["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );
    assert_eq!(
        effective["proxy-providers"]["hk-provider"]["override"]["override-expr"]
            .as_sequence()
            .and_then(|seq| seq.first())
            .and_then(serde_yaml::Value::as_str),
        Some("name contains 'IEPL'")
    );

    // Reject conflicting inline.dialer-proxy + with.dialer.
    let conflict_pipeline = r#"version: 1
steps:
  - id: stp-bad
    name: Conflict
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 203.0.113.55
          port: 1080
          dialer-proxy: Entry-JP
      dialer: Static-US
"#;
    let err = backend
        .profiles
        .preview_profile_merge(&profile_id, conflict_pipeline)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // Reject DFS cycle (Entry-JP -> Proxy group containing Entry-JP).
    let cycle_pipeline = r#"version: 1
steps:
  - id: stp-cycle
    name: Cycle via Group
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: Entry-JP
      dialer: Proxy
"#;
    let err = backend
        .profiles
        .preview_profile_merge(&profile_id, cycle_pipeline)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // Verify MCP PipelineGet redacts target.inline and target.uri secrets, and
    // PipelineUpsertStep restores destination-bound placeholders cleanly.
    let socket = unique_sock("p2-nine-ops-mcp");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineGet {
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            reply: tx,
        },
    );
    let got = rx.blocking_recv().unwrap().unwrap();
    let got_str = serde_json::to_string(&got).unwrap();
    assert!(!got_str.contains("inline-super-secret"));
    assert!(!got_str.contains("uri-super-secret"));

    // Round-trip redacted inline step with updated alias on same destination -> succeeds and preserves real password.
    let mut inline_step = got.pipeline["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "stp-inline")
        .unwrap()
        .clone();
    inline_step["with"]["alias"] = serde_json::json!("Inline-Exit-Renamed");
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            step: inline_step.clone(),
            position: None,
            expected_revision: Some(got.revision),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    let effective_after = backend.profiles.effective_value(&profile_id).unwrap();
    let renamed = effective_after["proxies"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|p| p["name"].as_str() == Some("Inline-Exit-Renamed"))
        .expect("renamed inline proxy");
    assert_eq!(renamed["password"].as_str(), Some("inline-super-secret"));

    // Attempting to redirect redacted inline step to a different server fails closed.
    inline_step["with"]["target"]["inline"]["server"] = serde_json::json!("evil.example.invalid");
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth,
            scope: "profile".into(),
            profile_id: Some(profile_id.as_str().into()),
            step: inline_step,
            position: None,
            expected_revision: None,
            reply: tx,
        },
    );
    let err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
}

#[cfg(unix)]
#[test]
fn phase2_subscription_refresh_lock_diff_auto_reselect_and_live_provider_nodes() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixListener;

    let mut nonce = [0u8; 4];
    getrandom::fill(&mut nonce).unwrap();
    let dir = PathBuf::from(format!("/tmp/vp2-{}", hex::encode(nonce)));
    fs::create_dir_all(&dir).unwrap();
    let config = super::BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        binary: super::tests::test_validator_binary(&dir, true),
        manifest: dir.join("missing-manifest.json"),
        controller: SocketAddr::from(([127, 0, 0, 1], pick_free_port())),
        secret: "secret".into(),
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.join("recovery.json"),
        helper_socket: dir.join("helper.sock"),
        data_dir: dir.clone(),
    };
    fs::create_dir_all(config.internal_socket().parent().unwrap()).unwrap();
    let dummy_runtime = dir.join("runtime.yaml");
    fs::write(&dummy_runtime, "mode: rule\n").unwrap();
    let mut backend = Backend::new(config.clone()).unwrap();
    let profile_id = ProfileId::parse("airport").unwrap();
    let yaml_v1 = r#"mixed-port: 7897
proxies:
  - name: JP-Old
    type: socks5
    server: 198.51.100.3
    port: 1080
    username: jp
    password: jp-secret-unique
  - name: Dup-A
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: same-dup-password
  - name: Dup-B
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: same-dup-password
proxy-groups:
  - name: Proxy
    type: select
    proxies: [JP-Old, DIRECT]
  - name: Ambiguous
    type: select
    proxies: [Dup-A, Dup-B, DIRECT]
rules:
  - MATCH,Proxy
"#;
    let yaml_v2 = r#"mixed-port: 7897
proxies:
  - name: JP-New
    type: SOCKS5
    server: 198.51.100.3
    port: 1080
    username: jp
    password: jp-secret-unique
  - name: Dup-New-1
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: same-dup-password
  - name: Dup-New-2
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-128-gcm
    password: same-dup-password
proxy-groups:
  - name: Proxy
    type: select
    proxies: [JP-New, DIRECT]
  - name: Ambiguous
    type: select
    proxies: [Dup-New-1, Dup-New-2, DIRECT]
rules:
  - MATCH,Proxy
"#;

    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Airport".into(),
                source: ProfileSource::Remote {
                    url: "https://example.invalid/sub.yaml".into(),
                },
                update_policy: UpdatePolicy::Manual,
                updated_at: 1000,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            yaml_v1,
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    // Attach mock Mihomo controller on the internal unix socket.
    let mihomo_cfg = crate::mihomo::MihomoConfig {
        binary: config.binary.clone(),
        working_dir: dir.clone(),
        controller: config.controller,
        secret: config.secret.clone(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(50),
        stop_timeout: Duration::from_secs(1),
        log_capacity: 64,
    };
    let supervisor = crate::mihomo::CoreSupervisor::new(mihomo_cfg, dummy_runtime).unwrap();
    let runtime = config.build_runtime().unwrap();
    backend.engine = Some(Engine {
        supervisor,
        runtime,
    });

    let listener = UnixListener::bind(config.internal_socket()).unwrap();
    let recorded_puts = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let puts_srv = recorded_puts.clone();

    // Serve 4 deterministic Mihomo REST calls:
    // 1) GET /proxies (before refresh)
    // 2) GET /proxies (after refresh)
    // 3) PUT /proxies/Proxy (unique auto-reselect -> JP-New)
    // 4) GET /providers/proxies (live read-only provider listing)
    let server_thread = std::thread::spawn(move || {
        let mut get_proxies_calls = 0usize;
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_len = rest.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_len];
            if content_len > 0 {
                reader.read_exact(&mut body).unwrap();
            }
            let body_str = String::from_utf8_lossy(&body).into_owned();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            let (method, path) = (parts[0], parts[1]);

            let (status, resp_body) = match (method, path) {
                ("GET", "/proxies") => {
                    get_proxies_calls += 1;
                    if get_proxies_calls == 1 {
                        (
                            "200 OK",
                            r#"{"proxies":{
                                "Proxy":{"type":"Selector","now":"JP-Old","all":["JP-Old","DIRECT"]},
                                "Ambiguous":{"type":"Selector","now":"Dup-A","all":["Dup-A","Dup-B","DIRECT"]},
                                "JP-Old":{"type":"Socks5"},
                                "Dup-A":{"type":"Shadowsocks"},
                                "Dup-B":{"type":"Shadowsocks"},"DIRECT":{"type":"Direct"}
                            }}"#,
                        )
                    } else {
                        (
                            "200 OK",
                            r#"{"proxies":{
                                "Proxy":{"type":"Selector","now":"DIRECT","all":["JP-New","DIRECT"]},
                                "Ambiguous":{"type":"Selector","now":"DIRECT","all":["Dup-New-1","Dup-New-2","DIRECT"]},
                                "JP-New":{"type":"Socks5"},
                                "Dup-New-1":{"type":"Shadowsocks"},
                                "Dup-New-2":{"type":"Shadowsocks"},"DIRECT":{"type":"Direct"}
                            }}"#,
                        )
                    }
                }
                ("PUT", p) => {
                    puts_srv.lock().unwrap().push((p.to_owned(), body_str));
                    ("204 No Content", "")
                }
                ("GET", "/providers/proxies") => (
                    "200 OK",
                    r#"{"providers":{
                        "default":{"vehicleType":"Compatible","proxies":[{"name":"JP-New","type":"Socks5"}]},
                        "hk-provider":{"vehicleType":"HTTP","proxies":[{"name":"HK-IEPL-01","type":"Vless","udp":true,"history":[{"delay":31}]}]}
                    }}"#,
                ),
                other => panic!("unexpected mock Mihomo request: {other:?}"),
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        }
    });

    // 1. Snapshot pre-refresh selections.
    let pre_selections = backend.snapshot_select_group_selections();
    assert_eq!(
        pre_selections.groups.get("Proxy").map(String::as_str),
        Some("JP-Old")
    );
    assert_eq!(
        pre_selections.groups.get("Ambiguous").map(String::as_str),
        Some("Dup-A")
    );

    // 2. Rotate previous.yaml, write source.yaml + minimal lock.json.
    backend
        .profiles
        .replace_yaml(&profile_id, yaml_v2, 2000)
        .unwrap();

    // Verify the compact source lock and stable identity map.
    let lock_path = backend
        .profiles
        .paths()
        .profile_lock_file(profile_id.as_str());
    let lock_raw: serde_json::Value =
        serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
    let lock_obj = lock_raw.as_object().unwrap();
    assert_eq!(lock_obj.len(), 4);
    assert!(crate::config::is_valid_node_id(
        lock_obj["node_ids"]["JP-New"].as_str().unwrap()
    ));
    assert_eq!(lock_obj["version"], 1);
    assert_eq!(lock_obj["refreshed_at"], 2000);
    assert_eq!(
        lock_obj["source_sha256"].as_str(),
        Some(crate::config::lock::sha256_hex(yaml_v2.as_bytes()).as_str())
    );

    // Verify on-demand diff classifies unique rename + ambiguous duplicate.
    let diff = backend
        .profiles
        .profile_subscription_diff(&profile_id)
        .unwrap()
        .expect("previous.yaml exists");
    assert_eq!(diff.renamed.len(), 1);
    assert_eq!(diff.renamed[0].old_name, "JP-Old");
    assert_eq!(diff.renamed[0].new_name, "JP-New");
    assert_eq!(diff.ambiguous_fingerprints.len(), 1);

    // 3. Apply auto-reselections: ONLY Proxy -> JP-New fires; Ambiguous is skipped + warned!
    let applied = backend.apply_subscription_refresh_reselections(&profile_id, &pre_selections);
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].group, "Proxy");
    assert_eq!(applied[0].next_selected, "JP-New");
    assert!(
        backend
            .app_log_buffer
            .iter()
            .any(|ev| ev.level == "warning" && ev.payload.contains("ambiguous duplicate"))
    );

    // 4. Verify MCP verge_nodes_list(source="provider") returns live read-only provider node
    // without faking content_fp/proxy, skipping Compatible default provider!
    let socket = unique_sock("p2-provider-list");
    let (ipc_server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &ipc_server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "provider".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let provider_list = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(provider_list.total_count, 1);
    let pnode = &provider_list.nodes[0];
    assert_eq!(pnode.origin, "provider");
    assert_eq!(pnode.provider.as_deref(), Some("hk-provider"));
    assert_eq!(pnode.name, "HK-IEPL-01");
    assert_eq!(pnode.node_ref, "provider:airport:hk-provider:HK-IEPL-01");
    assert!(pnode.read_only);
    assert!(pnode.content_fp.is_none());
    assert!(pnode.endpoint_fp.is_none());
    assert!(pnode.proxy.is_none());
    assert_eq!(pnode.delay_ms, Some(31));

    server_thread.join().unwrap();
    let puts = recorded_puts.lock().unwrap();
    assert_eq!(puts.len(), 1);
    assert_eq!(puts[0].0, "/proxies/Proxy");
    assert!(puts[0].1.contains("\"JP-New\""));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_undo_node_pool_blocks_removing_referenced_node_across_enabled_and_disabled_pipelines() {
    let mut nonce = [0u8; 4];
    getrandom::fill(&mut nonce).unwrap();
    let dir = PathBuf::from(format!("/tmp/vp2-undo-guard-{}", hex::encode(nonce)));
    fs::create_dir_all(&dir).unwrap();
    let config = super::BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        binary: super::tests::test_validator_binary(&dir, true),
        manifest: dir.join("missing-manifest.json"),
        controller: SocketAddr::from(([127, 0, 0, 1], pick_free_port())),
        secret: "secret".into(),
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.join("recovery.json"),
        helper_socket: dir.join("helper.sock"),
        data_dir: dir.clone(),
    };
    let mut backend = Backend::new(config).unwrap();
    let profile_id = ProfileId::parse("prof-guard").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Guard Profile".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 1000,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            "mixed-port: 7890\nproxies:\n  - name: Entry-JP\n    type: socks5\n    server: 198.51.100.1\n    port: 1080\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [Entry-JP, DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let socket = unique_sock("p2-undo-ref-guard");
    let (ipc_server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. Add a manual node via MCP (pushes a NodePool undo snapshot whose previous_nodes is empty).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &ipc_server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("US-Guarded".into()),
                tags: None,
                uri: None,
                yaml: None,
                proxy: Some(serde_json::json!({
                    "type": "socks5",
                    "server": "203.0.113.55",
                    "port": 1080,
                    "password": "pw-guarded"
                })),
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let upsert_out = rx.blocking_recv().unwrap().unwrap();
    let node_id = upsert_out.node_id;

    // 2. Reference that node in a DISABLED profile pipeline step (even disabled steps must block!).
    let ref_pipeline = format!(
        r#"version: 1
steps:
  - id: stp-disabled-ref
    name: Disabled ref to US-Guarded
    enabled: false
    op: proxy-node
    with:
      target:
        node-id: '{node_id}'
      groups: [Proxy]
"#
    );
    backend
        .profiles
        .set_profile_merge_yaml(&profile_id, &ref_pipeline)
        .unwrap();

    // 3. Attempting MCP revert on the NodePool snapshot MUST fail with ErrorCode::Conflict!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &ipc_server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: None,
            reply: tx,
        },
    );
    let conflict = rx
        .blocking_recv()
        .unwrap()
        .expect_err("undo removing referenced manual node must reject with Conflict");
    assert_eq!(conflict.code, ErrorCode::Conflict);
    assert!(conflict.message.contains("stp-disabled-ref"));
    assert!(conflict.message.contains(&node_id));
    assert!(
        backend.profiles.nodes().get(&node_id).is_some(),
        "manual node must remain intact after rejected undo"
    );

    // 4. After clearing the pipeline reference, revert succeeds cleanly.
    backend
        .profiles
        .set_profile_merge_yaml(&profile_id, "version: 1\nsteps: []\n")
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &ipc_server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: None,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert!(backend.profiles.nodes().get(&node_id).is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn selector_auto_reselection_runs_only_on_subscription_refresh_not_local_yaml_edits() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixListener;

    let mut nonce = [0u8; 4];
    getrandom::fill(&mut nonce).unwrap();
    let dir = PathBuf::from(format!("/tmp/vp2-reselect-{}", hex::encode(nonce)));
    fs::create_dir_all(&dir).unwrap();
    let mixed_port = pick_free_port();
    let fake_core = dir.join("fake-core.sh");
    fs::write(
        &fake_core,
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do if [ \"$arg\" = \"-t\" ]; then exit 0; fi; done\nexec python3 -c \"import socket,signal,time,sys\ns=socket.socket();s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1);s.bind(('127.0.0.1',{mixed_port}));s.listen(5)\nsignal.signal(signal.SIGTERM,lambda *_:sys.exit(0))\nwhile True:time.sleep(1)\"\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&fake_core, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let config = super::BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        binary: fake_core,
        manifest: dir.join("missing-manifest.json"),
        controller: SocketAddr::from(([127, 0, 0, 1], pick_free_port())),
        secret: "secret".into(),
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.join("recovery.json"),
        helper_socket: dir.join("helper.sock"),
        data_dir: dir.clone(),
    };
    fs::create_dir_all(config.internal_socket().parent().unwrap()).unwrap();
    let dummy_runtime = dir.join("runtime.yaml");
    fs::write(&dummy_runtime, "mode: rule\n").unwrap();
    let mut backend = Backend::new(config.clone()).unwrap();
    let profile_id = ProfileId::parse("remote-sub").unwrap();

    let yaml_v1 = format!(
        r#"mixed-port: {mixed_port}
proxies:
  - name: JP-Old
    type: socks5
    server: 198.51.100.10
    port: 1080
    password: secret-jp
proxy-groups:
  - name: Proxy
    type: select
    proxies: [JP-Old, DIRECT]
rules:
  - MATCH,Proxy
"#
    );
    let yaml_local_edit = format!(
        r#"mixed-port: {mixed_port}
proxies:
  - name: JP-Local-Renamed
    type: socks5
    server: 198.51.100.10
    port: 1080
    password: secret-jp
proxy-groups:
  - name: Proxy
    type: select
    proxies: [JP-Local-Renamed, DIRECT]
rules:
  - MATCH,Proxy
"#
    );
    let yaml_remote_refresh = format!(
        r#"mixed-port: {mixed_port}
proxies:
  - name: JP-Remote-Refreshed
    type: socks5
    server: 198.51.100.10
    port: 1080
    password: secret-jp
proxy-groups:
  - name: Proxy
    type: select
    proxies: [DIRECT, JP-Remote-Refreshed]
rules:
  - MATCH,Proxy
"#
    );

    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Remote Sub".into(),
                source: ProfileSource::Remote {
                    url: "https://example.com/sub.yaml".into(),
                },
                update_policy: UpdatePolicy::Manual,
                updated_at: 1000,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            &yaml_v1,
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(event_tx)));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    let mihomo_cfg = crate::mihomo::MihomoConfig {
        binary: config.binary.clone(),
        working_dir: dir.clone(),
        controller: config.controller,
        secret: config.secret.clone(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(50),
        stop_timeout: Duration::from_secs(1),
        log_capacity: 64,
    };
    let mut supervisor = crate::mihomo::CoreSupervisor::new(mihomo_cfg, dummy_runtime).unwrap();
    supervisor.set_internal_socket(config.internal_socket());
    let runtime = config.build_runtime().unwrap();
    backend.engine = Some(Engine {
        supervisor,
        runtime,
    });

    let listener = UnixListener::bind(config.internal_socket()).unwrap();
    let recorded_proxy_puts = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let puts_srv = recorded_proxy_puts.clone();
    let get_proxies_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let get_proxies_srv = get_proxies_calls.clone();
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_srv = stop_flag.clone();
    listener.set_nonblocking(true).unwrap();

    let configs_json = format!(r#"{{"mode":"rule","mixed-port":{mixed_port}}}"#);
    let server_thread = std::thread::spawn(move || {
        while !stop_srv.load(std::sync::atomic::Ordering::Relaxed) {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            stream.set_nonblocking(false).unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                continue;
            }
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_len = rest.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_len];
            if content_len > 0 {
                reader.read_exact(&mut body).unwrap();
            }
            let body_str = String::from_utf8_lossy(&body).into_owned();
            let parts: Vec<&str> = request_line.split_whitespace().collect();
            let (method, path) = (parts[0], parts[1]);

            let (status, resp_body): (&str, String) = match (method, path) {
                ("GET", "/version") => ("200 OK", r#"{"version":"v1.19.36"}"#.into()),
                ("GET", "/configs") => ("200 OK", configs_json.clone()),
                ("PUT", p) if p.starts_with("/configs") => ("204 No Content", String::new()),
                ("GET", "/proxies") => {
                    let call_no =
                        get_proxies_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    if call_no == 1 {
                        (
                            "200 OK",
                            r#"{"proxies":{"Proxy":{"type":"Selector","now":"JP-Local-Renamed","all":["JP-Local-Renamed","DIRECT"]},"JP-Local-Renamed":{"type":"Socks5"},"DIRECT":{"type":"Direct"}}}"#
                                .into(),
                        )
                    } else {
                        // Each restart falls back to DIRECT. The second refresh
                        // starts with the selection restored by the first PUT.
                        let now = if call_no == 3 || call_no == 4 {
                            "JP-Remote-Refreshed"
                        } else {
                            "DIRECT"
                        };
                        let response = serde_json::json!({"proxies": {
                            "Proxy": {"type":"Selector","now":now,"all":["DIRECT","JP-Remote-Refreshed"]},
                            "Kept": {"type":"Selector","now":"JP-Remote-Refreshed","all":["DIRECT","JP-Remote-Refreshed"]},
                            "GLOBAL": {"type":"Selector","now":now,"all":["DIRECT","JP-Remote-Refreshed"]},
                            "Auto": {"type":"URLTest","now":now,"all":["DIRECT","JP-Remote-Refreshed"]},
                            "JP-Remote-Refreshed": {"type":"Socks5"},
                            "DIRECT": {"type":"Direct"}
                        }});
                        ("200 OK", response.to_string())
                    }
                }
                ("PUT", p) if p.starts_with("/proxies/") => {
                    puts_srv.lock().unwrap().push((p.to_owned(), body_str));
                    ("204 No Content", String::new())
                }
                other => panic!("unexpected mock Mihomo request: {other:?}"),
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    // 1. Generic local UpdateProfileYaml MUST NOT query /proxies or trigger selector auto-reselection!
    backend
        .execute_profile(AppCommand::UpdateProfileYaml {
            id: profile_id.clone(),
            yaml: yaml_local_edit,
        })
        .unwrap();
    assert_eq!(
        get_proxies_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "local UpdateProfileYaml must NOT snapshot/diff selectors for auto-reselection"
    );
    assert!(
        recorded_proxy_puts.lock().unwrap().is_empty(),
        "local UpdateProfileYaml must NOT auto-reselect proxy groups"
    );

    // 2. MCP async remote subscription refresh (`DaemonMcpCommit::UpdateProfileYaml`) MUST auto-reselect!
    let socket = unique_sock("p2-reselect-mcp");
    let (ipc_server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let expected_meta = backend.profiles.profile_instance_meta(&profile_id);
    super::mcp::handle_commit(
        &mut backend,
        &ipc_server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth,
            profile_id: profile_id.clone(),
            profile_name: "Remote Sub".into(),
            expected_instance_meta: expected_meta,
            result: Ok(crate::application::FetchedProfile {
                yaml: yaml_remote_refresh.clone(),
                subscription: crate::domain::SubscriptionUsage {
                    total_bytes: Some(900),
                    ..Default::default()
                },
            }),
            reply: tx,
        },
    );
    rx.blocking_recv().unwrap().unwrap();
    assert_eq!(recorded_proxy_puts.lock().unwrap().len(), 1);

    assert_eq!(
        backend
            .profiles
            .list()
            .iter()
            .find(|p| p.id == profile_id)
            .unwrap()
            .subscription
            .total_bytes,
        Some(900)
    );

    // No restart means no post-refresh write, even if a user switches nodes.
    let job = backend
        .update_scheduler
        .claim_manual(&backend.profiles, &profile_id)
        .unwrap();
    backend
        .commit_remote_profile_update(&job.id, Ok(yaml_remote_refresh.as_str().into()))
        .unwrap();
    assert!(
        backend
            .profiles
            .list()
            .iter()
            .find(|p| p.id == profile_id)
            .unwrap()
            .subscription
            .is_empty()
    );
    backend.update_scheduler.finish(&job.id);
    assert_eq!(recorded_proxy_puts.lock().unwrap().len(), 1);
    assert_eq!(
        get_proxies_calls.load(std::sync::atomic::Ordering::SeqCst),
        3
    );

    // A changed runtime restarts Mihomo without renaming any nodes.
    let yaml_remote_refresh = format!("log-level: debug\n{yaml_remote_refresh}");
    let job = backend
        .update_scheduler
        .claim_manual(&backend.profiles, &profile_id)
        .unwrap();
    backend
        .commit_remote_profile_update(&job.id, Ok(yaml_remote_refresh.as_str().into()))
        .unwrap();
    backend.update_scheduler.finish(&job.id);

    if let Some(engine) = &mut backend.engine {
        let _ = engine.supervisor.stop();
    }
    stop_flag.store(true, std::sync::atomic::Ordering::Relaxed);
    server_thread.join().unwrap();

    let puts = recorded_proxy_puts.lock().unwrap();
    assert_eq!(puts.len(), 2);
    for (path, body) in puts.iter() {
        assert_eq!(path, "/proxies/Proxy");
        assert!(body.contains("\"JP-Remote-Refreshed\""));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn daemon_startup_cleans_stale_probe_dirs_and_preserves_profile_compiled_dirs() {
    let dir = std::env::temp_dir().join(format!(
        "verge-gpui-startup-probe-cleanup-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let compiled_dir = crate::config::DataPaths::new(&dir).compiled_dir();
    let stale_a = compiled_dir.join("probe-1700000000000-aaaa");
    let stale_b = compiled_dir.join("probe-1700000000001-bbbb");
    let profile_dir = compiled_dir.join("daily-profile");
    fs::create_dir_all(&stale_a).unwrap();
    fs::write(stale_a.join("probe.yaml"), "mode: rule\n").unwrap();
    fs::create_dir_all(&stale_b).unwrap();
    fs::create_dir_all(&profile_dir).unwrap();
    fs::write(profile_dir.join("candidate.yaml"), "mode: rule\n").unwrap();

    let config = BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        binary: dir.join("missing-mihomo"),
        manifest: dir.join("missing-manifest.json"),
        controller: available_controller().unwrap(),
        secret: generate_secret().unwrap(),
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.join("recovery.json"),
        helper_socket: dir.join("helper.sock"),
        data_dir: dir.clone(),
    };
    let mut backend = Backend::new(config).unwrap();
    assert!(
        !stale_a.exists(),
        "stale probe dir A must be swept on startup"
    );
    assert!(
        !stale_b.exists(),
        "stale probe dir B must be swept on startup"
    );
    assert!(
        profile_dir.join("candidate.yaml").is_file(),
        "non-probe compiled profile dir must be preserved"
    );
    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn phase4_node_pool_gui_commands_end_to_end() {
    let (mut backend, dir) = super::tests::test_backend("p4-node-pool-gui");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let listed = backend
        .execute_profile(AppCommand::ListNodes {
            source: "all".into(),
            include_hidden: false,
            profile_id: None,
        })
        .unwrap();
    let AppCommandOutput::NodesList(listed) = listed.output else {
        panic!("expected nodes list output");
    };
    assert_eq!(listed.revision, 0);
    assert_eq!(listed.source, "all");
    assert!(listed.nodes.is_empty());

    let upserted = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Home Exit".into()),
            tags: Some(vec!["home".into()]),
            uri: Some("socks5://alice:pass-secret@104.28.41.91:1080?udp=true#US%20Home".into()),
            yaml: None,
            proxy: None,
            expected_revision: Some(0),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(upserted) = upserted.output else {
        panic!("expected manual node upsert output");
    };
    assert!(upserted.created);
    assert_eq!(upserted.revision, 1);
    assert!(crate::config::is_valid_node_id(&upserted.node_id));
    assert!(
        !serde_json::to_string(&upserted)
            .unwrap()
            .contains("pass-secret")
    );
    let node_id = upserted.node_id.clone();

    let conflict = backend.execute_profile(AppCommand::UpsertManualNode {
        node_id: Some(node_id.clone()),
        display_name: None,
        tags: None,
        uri: None,
        yaml: None,
        proxy: None,
        expected_revision: Some(0),
    });
    assert!(matches!(conflict, Err(error) if error.code == ErrorCode::Conflict));

    let listed = backend
        .execute_profile(AppCommand::ListNodes {
            source: "manual".into(),
            include_hidden: false,
            profile_id: None,
        })
        .unwrap();
    let AppCommandOutput::NodesList(listed) = listed.output else {
        panic!("expected nodes list output");
    };
    assert_eq!(listed.total_count, 1);
    assert_eq!(listed.nodes[0].source, "manual");
    assert_eq!(listed.nodes[0].source_label, "Manual");
    assert_eq!(listed.nodes[0].node_id.as_deref(), Some(node_id.as_str()));
    let reveal = AppCommand::GetNodeYaml {
        node_ref: listed.nodes[0].node_ref.clone(),
        name: listed.nodes[0].name.clone(),
    };
    assert!(!is_agent_allowed(&UiRequest::Profile(reveal.clone())));
    assert!(
        !serde_json::to_string(&listed)
            .unwrap()
            .contains("pass-secret")
    );
    let AppCommandOutput::NodeYaml(yaml) = backend.execute_profile(reveal).unwrap().output else {
        panic!("expected full node configuration");
    };
    assert!(yaml.contains("pass-secret"));
    assert!(yaml.contains("Home Exit"));

    let hidden = backend
        .execute_profile(AppCommand::SetNodeHidden {
            node_id: Some(node_id.clone()),
            node_ref: None,
            hidden: true,
            expected_revision: Some(1),
        })
        .unwrap();
    let AppCommandOutput::NodeHiddenUpdated(hidden) = hidden.output else {
        panic!("expected node hidden output");
    };
    assert!(hidden.hidden);
    assert!(hidden.changed);
    assert_eq!(hidden.revision, 2);

    let listed = backend
        .execute_profile(AppCommand::ListNodes {
            source: "all".into(),
            include_hidden: false,
            profile_id: None,
        })
        .unwrap();
    let AppCommandOutput::NodesList(listed) = listed.output else {
        panic!("expected nodes list output");
    };
    assert_eq!(listed.hidden_filtered_count, 1);
    assert!(listed.nodes.is_empty());

    let listed = backend
        .execute_profile(AppCommand::ListNodes {
            source: "all".into(),
            include_hidden: true,
            profile_id: None,
        })
        .unwrap();
    let AppCommandOutput::NodesList(listed) = listed.output else {
        panic!("expected nodes list output");
    };
    assert_eq!(listed.total_count, 1);
    assert!(listed.nodes[0].hidden);

    let deleted = backend
        .execute_profile(AppCommand::DeleteManualNode {
            node_id: node_id.clone(),
            expected_revision: Some(2),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeDeleted {
        node_id: deleted_id,
        revision,
        summary,
    } = deleted.output
    else {
        panic!("expected manual node deleted output");
    };
    assert_eq!(deleted_id, node_id);
    assert_eq!(revision, 3);
    assert!(summary.contains("Deleted manual node"));

    let missing = backend.execute_profile(AppCommand::DeleteManualNode {
        node_id,
        expected_revision: Some(3),
    });
    assert!(matches!(missing, Err(error) if error.code == ErrorCode::NotFound));

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn phase4_composed_profile_gui_commands_end_to_end() {
    let (mut backend, dir) = super::tests::test_backend("p4-composed-gui");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let source_id = ProfileId::parse("airport").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: source_id.clone(),
                name: "Airport".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            r#"mode: rule
proxies:
  - name: Japan-SS
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: composed-unit-secret
  - name: Skip-HTTP
    type: http
    server: 198.51.100.11
    port: 8080
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Japan-SS, DIRECT]
rules:
  - MATCH,Proxy
"#,
        )
        .unwrap();
    backend.profiles.select(&source_id).unwrap();

    let manual = backend
        .profiles
        .upsert_manual_node(
            crate::config::parse_proxy_uri(
                "socks5://home_u:home-pass@104.28.41.91:1080?udp=true#US%20Home",
            )
            .unwrap()
            .into(),
            None,
            100,
        )
        .unwrap();

    let subscription_node = backend
        .profiles
        .subscription_nodes(Some(&source_id))
        .unwrap()
        .into_iter()
        .find(|node| node.name == "Japan-SS")
        .unwrap();
    let recipe = crate::domain::ComposedRecipe {
        nodes: vec![
            crate::domain::ComposedNode {
                node_id: manual.node_id.clone(),
                alias: Some("Home-Exit".into()),
                dialer: None,
            },
            crate::domain::ComposedNode {
                node_id: subscription_node.node_id,
                alias: Some("Japan-SS".into()),
                dialer: None,
            },
        ],
        groups: vec![crate::domain::ComposedGroupSpec {
            name: "Proxy".into(),
            group_type: "select".into(),
            proxies: vec!["Home-Exit".into(), "Japan-SS".into()],
            ..Default::default()
        }],
        routing: crate::domain::ComposedRouting {
            rules: vec![crate::domain::ComposedRoute {
                rule: Some("DOMAIN-SUFFIX,example.com".into()),
                target: "Proxy".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    let composed = backend
        .execute_profile(AppCommand::ComposeProfile {
            id: None,
            name: "Composed Home".into(),
            recipe: Box::new(recipe.clone()),
        })
        .unwrap();
    let AppCommandOutput::ComposedProfile(composed) = composed.output else {
        panic!("expected composed profile output");
    };
    assert!(composed.id.as_str().starts_with("composed-"));
    assert_eq!(composed.name, "Composed Home");
    assert!(composed.missing_node_ids.is_empty());
    assert!(!composed.yaml.contains("\ndns:"));
    assert!(composed.yaml.contains("Home-Exit"));
    assert!(composed.yaml.contains("Japan-SS"));
    assert!(!composed.yaml.contains("Skip-HTTP"));
    assert!(!composed.yaml.contains("GEOSITE,"));
    assert_eq!(composed.node_count, 2);
    assert!(composed.yaml.contains("DOMAIN-SUFFIX,example.com,Proxy"));
    let first_yaml = composed.yaml.clone();
    let composed_id = composed.id.clone();
    let composed_path = dir
        .join("profiles")
        .join(composed_id.as_str())
        .join("source.yaml");
    assert_eq!(fs::read_to_string(&composed_path).unwrap(), first_yaml);

    let profiles = backend.execute_profile(AppCommand::ListProfiles).unwrap();
    let AppCommandOutput::Profiles { profiles, selected } = profiles.output else {
        panic!("expected profiles output");
    };
    assert_eq!(selected.as_ref(), Some(&source_id));
    let stored = profiles
        .iter()
        .find(|profile| profile.id == composed_id)
        .expect("composed profile must be persisted");
    assert!(stored.is_composed());
    assert_eq!(stored.kind_str(), "composed");
    assert_eq!(
        backend.profiles.composed_recipe(&composed_id).unwrap(),
        recipe
    );
    assert!(
        backend
            .profiles
            .subscription_nodes(None)
            .unwrap()
            .iter()
            .all(|entry| entry.profile_id != composed_id.as_str())
    );

    backend
        .execute_profile(AppCommand::UpdateProfileDetails {
            id: composed_id.clone(),
            name: "Renamed".into(),
            source: stored.source.clone(),
            update_policy: UpdatePolicy::Manual,
            user_agent: None,
        })
        .unwrap();
    let reopened = crate::config::FileProfileStore::open(&dir).unwrap();
    let renamed = reopened
        .list()
        .iter()
        .find(|p| p.id == composed_id)
        .unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(reopened.composed_recipe(&composed_id).unwrap(), recipe);

    // Deep-copy guarantee: deleting the manual node must not mutate the existing source.yaml.
    let deleted = backend
        .execute_profile(AppCommand::DeleteManualNode {
            node_id: manual.node_id.clone(),
            expected_revision: Some(1),
        })
        .unwrap();
    assert!(matches!(
        deleted.output,
        AppCommandOutput::ManualNodeDeleted { .. }
    ));
    assert_eq!(fs::read_to_string(&composed_path).unwrap(), first_yaml);

    // Explicit regenerate reports the missing node, keeps its original reference, and rotates previous.yaml.
    let regenerate = AppCommand::RegenerateComposedProfile {
        id: composed_id.clone(),
    };
    let review = backend.execute_profile(regenerate.clone()).unwrap();
    assert!(matches!(
        review.output,
        AppCommandOutput::CompositionReview { node_count: 1, .. }
    ));
    assert_eq!(fs::read_to_string(&composed_path).unwrap(), first_yaml);
    let regenerated = backend
        .execute_profile_with_context(
            regenerate,
            CommandContext {
                actor: CommandActor::UserInterface,
                approval: Some(CommandApproval {
                    max_risk: crate::domain::CommandRisk::Destructive,
                }),
            },
        )
        .unwrap();
    let AppCommandOutput::ComposedProfile(regenerated) = regenerated.output else {
        panic!("expected composed profile output");
    };
    assert_eq!(regenerated.missing_node_ids, vec![manual.node_id.clone()]);
    assert!(!regenerated.yaml.contains("Home-Exit"));
    assert!(regenerated.yaml.contains("Japan-SS"));
    assert!(
        regenerated
            .warnings
            .iter()
            .any(|warning| warning.contains(&manual.node_id))
    );
    let previous_path = dir
        .join("profiles")
        .join(composed_id.as_str())
        .join("previous.yaml");
    assert_eq!(fs::read_to_string(&previous_path).unwrap(), first_yaml);
    assert_eq!(
        fs::read_to_string(&composed_path).unwrap(),
        regenerated.yaml
    );
    assert_eq!(
        backend.profiles.composed_recipe(&composed_id).unwrap(),
        recipe
    );

    // Regenerating a non-composed profile is rejected.
    let not_composed = backend.execute_profile(AppCommand::RegenerateComposedProfile {
        id: source_id.clone(),
    });
    assert!(matches!(not_composed, Err(error) if error.code == ErrorCode::InvalidInput));

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn phase4_pipeline_config_gui_commands_end_to_end() {
    let (mut backend, dir) = super::tests::test_backend("p4-pipeline-gui");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("main").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Main".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            "mixed-port: 7897\nmode: rule\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let initial = backend
        .execute_profile(AppCommand::GetPipelineConfig { id: None })
        .unwrap();
    let AppCommandOutput::PipelineConfig {
        id,
        yaml,
        enabled,
        revision,
        steps,
        ..
    } = initial.output
    else {
        panic!("expected pipeline config output");
    };
    assert!(id.is_none());
    assert_eq!(yaml, "version: 1\nsteps: []\n");
    assert_eq!(enabled, Some(false));
    assert!(steps.is_empty());

    let commented_yaml = r#"# keep this header comment
version: 1
steps:
  - id: stp-global
    name: Keep Comment Step
    enabled: true
    op: prepend-rules
    with:
      rules:
        - DOMAIN,keep.example.com,DIRECT
"#;
    let saved = backend
        .execute_profile(AppCommand::SavePipelineConfig {
            id: None,
            yaml: commented_yaml.into(),
            enabled: Some(true),
            expected_revision: Some(revision.clone()),
        })
        .unwrap();
    let AppCommandOutput::PipelineConfig {
        yaml: saved_yaml,
        enabled: saved_enabled,
        steps: saved_steps,
        revision: saved_revision,
        ..
    } = saved.output
    else {
        panic!("expected pipeline config output");
    };
    assert_eq!(saved_yaml, commented_yaml);
    assert_eq!(saved_enabled, Some(true));
    assert_eq!(saved_steps.len(), 1);
    assert_eq!(saved_steps[0]["id"], "stp-global");
    assert_ne!(saved_revision, revision);
    let global_path = dir.join("profiles/global-pipeline.yaml");
    assert_eq!(fs::read_to_string(&global_path).unwrap(), commented_yaml);

    // Stale CAS revision must be rejected.
    let stale = backend.execute_profile(AppCommand::SavePipelineConfig {
        id: None,
        yaml: commented_yaml.into(),
        enabled: Some(true),
        expected_revision: Some("stale-revision".into()),
    });
    assert!(matches!(stale, Err(error) if error.code == ErrorCode::Conflict));

    let profile_yaml = r#"# profile pipeline comment
version: 1
steps:
  - id: stp-profile
    name: Profile Append
    enabled: true
    op: append-rules
    with:
      rules:
        - DOMAIN,profile.example.com,DIRECT
"#;
    let profile_saved = backend
        .execute_profile(AppCommand::SavePipelineConfig {
            id: Some(profile_id.clone()),
            yaml: profile_yaml.into(),
            enabled: Some(true),
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::PipelineConfig {
        id: saved_id,
        yaml: saved_profile_yaml,
        enabled: saved_profile_enabled,
        steps: saved_profile_steps,
        ..
    } = profile_saved.output
    else {
        panic!("expected pipeline config output");
    };
    assert_eq!(saved_id.as_ref(), Some(&profile_id));
    assert_eq!(saved_profile_yaml, profile_yaml);
    assert_eq!(saved_profile_enabled, Some(true));
    assert_eq!(saved_profile_steps.len(), 1);
    assert_eq!(saved_profile_steps[0]["id"], "stp-profile");

    let read_profile = backend
        .execute_profile(AppCommand::GetPipelineConfig {
            id: Some(profile_id.clone()),
        })
        .unwrap();
    let AppCommandOutput::PipelineConfig {
        yaml: read_profile_yaml,
        enabled: read_profile_enabled,
        steps: read_profile_steps,
        ..
    } = read_profile.output
    else {
        panic!("expected pipeline config output");
    };
    assert_eq!(read_profile_yaml, profile_yaml);
    assert_eq!(read_profile_enabled, Some(true));
    assert_eq!(read_profile_steps.len(), 1);

    // Agent-connection writes must reject JS mutations of network fields.
    let agent_ctx = CommandContext {
        actor: CommandActor::Agent,
        approval: Some(CommandApproval {
            max_risk: crate::domain::CommandRisk::Destructive,
        }),
    };
    let agent_js_yaml = r#"version: 1
steps:
  - id: stp-js
    name: Agent JS
    enabled: true
    op: js
    with:
      code: |
        function main(config) { config["mixed-port"] = 1234; return config; }
"#;
    let rejected = backend.execute_with_context(
        UiRequest::Profile(AppCommand::SavePipelineConfig {
            id: None,
            yaml: agent_js_yaml.into(),
            enabled: None,
            expected_revision: None,
        }),
        agent_ctx,
    );
    let UiResponse::Profile { result, .. } = rejected else {
        panic!("expected profile response");
    };
    assert!(matches!(
        result,
        Err(error) if error.code == ErrorCode::PermissionDenied
    ));
    assert_eq!(fs::read_to_string(&global_path).unwrap(), commented_yaml);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn phase4_gui_probe_node_ip_returns_started_and_realtime_event_roundtrips() {
    let (mut backend, dir) = super::tests::test_backend("p4-probe-gui");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let created = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Probe Me".into()),
            tags: None,
            uri: Some("socks5://bob:pass@203.0.113.9:1080#Probe%20Me".into()),
            yaml: None,
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(created) = created.output else {
        panic!("expected manual node upsert output");
    };

    let started = backend
        .execute_profile(AppCommand::ProbeNodeIp {
            node_ids: vec![created.node_id.clone()],
            node_refs: Vec::new(),
            timeout_secs: Some(5),
        })
        .unwrap();
    let AppCommandOutput::NodeProbeStarted { requested, summary } = started.output else {
        panic!("expected node probe started output");
    };
    assert_eq!(requested, 1);
    assert!(summary.contains("1 node"));

    let empty = backend.execute_profile(AppCommand::ProbeNodeIp {
        node_ids: Vec::new(),
        node_refs: Vec::new(),
        timeout_secs: None,
    });
    assert!(matches!(empty, Err(error) if error.code == ErrorCode::InvalidInput));

    let provider = backend.execute_profile(AppCommand::ProbeNodeIp {
        node_ids: Vec::new(),
        node_refs: vec!["provider:airport:http:HK".into()],
        timeout_secs: None,
    });
    assert!(matches!(provider, Err(error) if error.code == ErrorCode::ValidationFailed));

    let event = crate::domain::RealtimeEvent::NodeProbeCompleted {
        revision: 7,
        items: vec![crate::domain::NodeProbeCompletedItem {
            node_ref: format!("manual:{}", created.node_id),
            node_id: created.node_id.clone(),
            dialers: Vec::new(),
            ipv4: None,
            ipv6: None,
            ipv4_error: Some("probe timeout".into()),
            ipv6_error: None,
            probed_at: 1_700_000_000,
            provider_id: "auto".into(),
            revision: "0123456789abcdef".into(),
        }],
    };
    let wire = serde_json::to_value(&event).unwrap();
    assert_eq!(wire["type"], "node_probe_completed");
    assert_eq!(wire["value"]["revision"], 7);
    assert_eq!(
        wire["value"]["items"][0]["node_ref"],
        format!("manual:{}", created.node_id)
    );
    assert_eq!(wire["value"]["items"][0]["node_id"], created.node_id);
    assert_eq!(wire["value"]["items"][0]["revision"], "0123456789abcdef");
    let decoded: crate::domain::RealtimeEvent = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded, event);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn node_probe_ip_validation_metrics_enrichment_stale_revision_and_delete_cleanup() {
    let (mut backend, dir) = super::tests::test_backend("p3-node-probe-telemetry");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("p3_airport").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "P3 Airport".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            "mixed-port: 7897\nmode: rule\nproxies:\n  - name: Relay-JP\n    type: socks5\n    server: 198.51.100.10\n    port: 1080\n    password: relay-secret\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [Relay-JP, DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let socket = unique_sock("p3-node-probe");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. Create a manual residential SOCKS5 node.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("US Residential".into()),
                tags: Some(vec!["residential".into()]),
                uri: Some("socks5://home:pass-v1@104.28.41.91:1080?udp=true".into()),
                yaml: None,
                proxy: None,
                expected_revision: Some(0),
            },
            reply: tx,
        },
    );
    let created = rx.blocking_recv().unwrap().unwrap();
    let node_id = created.node_id.clone();
    let node_ref = format!("manual:{node_id}");
    let fp_v1 = created.node["content_fp"].as_str().unwrap().to_owned();
    let rev_v1 = crate::config::compute_route_revision_from_fps(&fp_v1, &[]);
    assert_eq!(rev_v1.len(), 16);

    // 2. Reject provider:... refs explicitly (in node_refs, node_ids, and dialers) with ValidationFailed.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeProbeIp {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: None,
                node_refs: Some(vec!["provider:p3_airport:hk-prov:HK-01".into()]),
                dialers: None,
                profile_id: None,
                timeout_secs: Some(10),
            },
            reply: tx,
        },
    );
    let prov_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(prov_err.code, ErrorCode::ValidationFailed);
    assert!(
        prov_err.message.to_ascii_lowercase().contains("read-only"),
        "expected read-only provider rejection message, got: {}",
        prov_err.message
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeProbeIp {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(vec!["provider:p3_airport:hk-prov:HK-01".into()]),
                node_refs: None,
                dialers: None,
                profile_id: None,
                timeout_secs: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeProbeIp {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(vec![node_id.clone()]),
                node_refs: None,
                dialers: Some(vec!["provider:p3_airport:hk-prov:HK-01".into()]),
                profile_id: None,
                timeout_secs: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // 3. Reject empty target list (InvalidInput) and oversized batches > 24 (ValidationFailed).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeProbeIp {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeProbeIpInput::default(),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let oversized: Vec<String> = (0..25).map(|i| format!("{i:08x}")).collect();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeProbeIp {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeProbeIpInput {
                node_ids: Some(oversized),
                node_refs: None,
                dialers: None,
                profile_id: None,
                timeout_secs: None,
            },
            reply: tx,
        },
    );
    let oversized_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(oversized_err.code, ErrorCode::ValidationFailed);
    assert!(oversized_err.message.contains("24"));

    // 4. Commit a probe observation via DaemonMcpCommit::RecordNodeProbeMetrics
    //    and verify atomic compact JSON persistence & verge_nodes_list enrichment (revision_stale = false).
    let v4_obs = crate::config::IpFamilyObservation {
        ip: "104.28.41.91".into(),
        country: Some("United States".into()),
        country_code: Some("US".into()),
        region: Some("California".into()),
        city: Some("San Jose".into()),
        asn: Some("AS7922".into()),
        org: Some("Comcast Cable Communications".into()),
        ip_type: Some("residential".into()),
        probed_at: 1_766_904_000,
        provider_id: "ipinfo".into(),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeProbeMetrics {
            auth: auth.clone(),
            timeout_secs: 15,
            provider: "ipinfo".into(),
            items: vec![super::mcp::CompletedNodeProbeItem {
                node_ref: node_ref.clone(),
                node_id: node_id.clone(),
                name: "US Residential".into(),
                dialers: Vec::new(),
                revision: rev_v1.clone(),
                probe: crate::network_test::NodeIpProbeResult {
                    ipv4: Some(v4_obs.clone()),
                    ipv6: None,
                    ipv4_error: None,
                    ipv6_error: Some("no IPv6 connectivity".into()),
                    provider_id: "ipinfo".into(),
                },
                probed_at: 1_766_904_000,
            }],
            reply: tx,
        },
    );
    let probe_out = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(probe_out.probed_count, 1);
    assert_eq!(probe_out.succeeded_count, 1);
    assert!(probe_out.results[0].metrics_saved);
    assert_eq!(probe_out.results[0].node_id, node_id);
    assert!(probe_out.results[0].dialers.is_empty());
    assert_eq!(probe_out.results[0].revision, rev_v1);
    assert_eq!(
        probe_out.results[0].ipv4.as_ref().unwrap().ip,
        "104.28.41.91"
    );
    assert_eq!(
        probe_out.results[0]
            .ipv4
            .as_ref()
            .unwrap()
            .ip_type
            .as_deref(),
        Some("residential")
    );
    let raw_metrics_json = fs::read_to_string(backend.config.paths().node_metrics_file()).unwrap();
    assert!(
        !raw_metrics_json.contains('\n'),
        "profiles/node-metrics.json must be compact JSON"
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "manual".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let listed_v1 = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(listed_v1.nodes.len(), 1);
    let metrics_v1 = listed_v1.nodes[0]
        .metrics
        .as_ref()
        .expect("verge_nodes_list must surface cached node metrics");
    assert!(metrics_v1.dialers.is_empty());
    assert_eq!(metrics_v1.revision, rev_v1);
    assert_eq!(metrics_v1.probed_at, 1_766_904_000);
    assert!(!metrics_v1.revision_stale);
    assert_eq!(metrics_v1.ipv4.as_ref().unwrap().ip, "104.28.41.91");
    assert!(metrics_v1.ipv6.is_none());

    // 4b. Renaming the manual node MUST NOT invalidate revision (revision_stale stays false).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: Some("US Residential Renamed".into()),
                tags: None,
                uri: Some("socks5://home:pass-v1@104.28.41.91:1080?udp=true".into()),
                yaml: None,
                proxy: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let _ = rx.blocking_recv().unwrap().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "manual".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let listed_renamed = rx.blocking_recv().unwrap().unwrap();
    assert!(
        !listed_renamed.nodes[0]
            .metrics
            .as_ref()
            .unwrap()
            .revision_stale,
        "renaming a manual node must not mark cached node metrics stale"
    );

    // 5. Rotate manual node password (keeping same node_id) -> content_fp & revision change ->
    //    verge_nodes_list MUST surface cached node metrics with revision_stale: true!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: Some("US Residential Renamed".into()),
                tags: None,
                uri: Some("socks5://home:pass-v2-rotated@104.28.41.91:1080?udp=true".into()),
                yaml: None,
                proxy: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let rotated = rx.blocking_recv().unwrap().unwrap();
    let fp_v2 = rotated.node["content_fp"].as_str().unwrap().to_owned();
    let rev_v2 = crate::config::compute_route_revision_from_fps(&fp_v2, &[]);
    assert_ne!(rev_v1, rev_v2);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodesList {
            source: "manual".into(),
            profile_id: None,
            include_hidden: false,
            reply: tx,
        },
    );
    let listed_v2 = rx.blocking_recv().unwrap().unwrap();
    let metrics_v2 = listed_v2.nodes[0]
        .metrics
        .as_ref()
        .expect("cached node metrics remain visible until re-probed");
    assert!(
        metrics_v2.revision_stale,
        "rotating manual node password must mark cached node metrics as revision_stale=true"
    );

    // 6. Mid-flight ReadOnly switch MUST reject DaemonMcpCommit::RecordNodeProbeMetrics!
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeProbeMetrics {
            auth: auth.clone(),
            timeout_secs: 15,
            provider: "ipinfo".into(),
            items: vec![super::mcp::CompletedNodeProbeItem {
                node_ref,
                node_id: node_id.clone(),
                name: "US Residential Renamed".into(),
                dialers: Vec::new(),
                revision: rev_v2,
                probe: crate::network_test::NodeIpProbeResult {
                    ipv4: Some(v4_obs.clone()),
                    ipv6: None,
                    ipv4_error: None,
                    ipv6_error: None,
                    provider_id: "ipinfo".into(),
                },
                probed_at: 1_766_905_000,
            }],
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Node metrics entry on disk was NOT overwritten while in ReadOnly mode.
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&node_id, &[])
            .unwrap()
            .probed_at,
        1_766_904_000
    );

    // 7. Re-enable ReadWrite and delete manual node -> node metrics entry MUST be cleaned up!
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: node_id.clone(),
            expected_revision: None,
            confirmed: true,
            reply: tx,
        },
    );
    let deleted = rx.blocking_recv().unwrap().unwrap();
    assert!(deleted.deleted);
    assert!(
        backend
            .profiles
            .node_metrics()
            .latest_for_node(&node_id)
            .is_none(),
        "deleting manual node must remove its cached node metrics entry"
    );
    // Re-open metrics store from disk to prove deletion was persisted.
    let reloaded_metrics = crate::config::NodeMetricsStore::open(&backend.config.paths()).unwrap();
    assert!(reloaded_metrics.latest_for_node(&node_id).is_none());

    let imported =
        crate::config::parse_proxy_uri("socks5://home:pw@203.0.113.8:1080#Other").unwrap();
    let other = backend
        .profiles
        .upsert_manual_node(imported.into(), None, 200)
        .unwrap();
    let other_rev = crate::config::compute_route_revision_from_fps(&other.content_fp, &[]);
    backend
        .profiles
        .record_node_metrics_batch(vec![crate::config::NodeMetricsEntry {
            node_id: other.node_id.clone(),
            dialers: Vec::new(),
            revision: other_rev,
            ipv4: Some(v4_obs.clone()),
            ipv6: None,
            delay_ms: None,
            probed_at: v4_obs.probed_at,
        }])
        .unwrap();
    let path = backend.config.paths().node_metrics_file();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth,
            node_id: other.node_id.clone(),
            expected_revision: None,
            confirmed: true,
            reply: tx,
        },
    );
    let deleted = rx.blocking_recv().unwrap().unwrap();
    assert!(deleted.deleted && deleted.undo_snapshot_id.is_some());
    assert!(backend.profiles.nodes().get(&other.node_id).is_none());
    assert!(
        backend
            .profiles
            .node_metrics()
            .latest_for_node(&other.node_id)
            .is_some()
    );

    server.shutdown();
    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn prepare_node_probe_batch_resolves_compiled_dialer_chains_sub_refs_and_clamps_timeout() {
    let (mut backend, dir) = super::tests::test_backend("p3-probe-chain-prep");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("p3_chain").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "P3 Chain".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            "mixed-port: 7897\nmode: rule\nproxies:\n  - name: Entry-JP\n    type: socks5\n    server: 198.51.100.10\n    port: 1080\n    password: entry-secret\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [Entry-JP, DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();
    backend.profiles.select(&profile_id).unwrap();

    let imported =
        crate::config::parse_proxy_uri("socks5://home:pass@104.28.41.91:1080?udp=true#US%20Home")
            .unwrap();
    let manual = backend
        .profiles
        .upsert_manual_node(imported.into(), None, 100)
        .unwrap();

    let pipeline_yaml = format!(
        "version: 1\nsteps:\n  - id: stp-chain-home\n    name: Chain Home via JP\n    enabled: true\n    op: proxy-node\n    with:\n      target:\n        node-id: '{}'\n      alias: Injected-Home\n      dialer: Entry-JP\n      groups:\n        - Proxy\n  - id: stp-clone\n    name: Alias source node\n    enabled: true\n    op: proxy-node\n    with:\n      target:\n        proxy: Entry-JP\n      alias: A-Clone\n      groups: [Proxy]\n",
        manual.node_id
    );
    backend
        .profiles
        .set_profile_merge_yaml(&profile_id, &pipeline_yaml)
        .unwrap();

    let sub_nodes = super::mcp::handle_nodes_list(
        &mut backend,
        "subscription",
        Some(profile_id.as_str()),
        false,
    )
    .unwrap()
    .nodes;
    assert_eq!(sub_nodes.len(), 1);
    let sub_id = sub_nodes[0]
        .node_id
        .clone()
        .expect("subscription node must expose 8-char node_id");
    assert_eq!(sub_id.len(), crate::config::nodes::NODE_ID_LEN);
    let sub_id_ref = sub_nodes[0].node_ref.clone();
    assert_eq!(sub_id_ref, format!("sub:{}:{sub_id}", profile_id.as_str()));

    // 1. Without profile_id -> standalone direct target (`dialers = []`), timeout clamped to 5.
    let direct_batch = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: Some(vec![manual.node_id.clone()]),
            node_refs: None,
            dialers: None,
            profile_id: None,
            timeout_secs: Some(1),
        },
    )
    .unwrap();
    assert_eq!(direct_batch.timeout_secs, 5);
    assert_eq!(direct_batch.targets.len(), 1);
    assert!(direct_batch.targets[0].dialers.is_empty());
    assert_eq!(direct_batch.targets[0].node_revision.len(), 16);
    assert_eq!(direct_batch.targets[0].spec.proxies.len(), 1);

    // 2. With profile_id (and dialers omitted) -> resolves 2-hop compiled dialer chain
    //    (`[Injected-Home, Entry-JP]`) with ordered dialers=[sub_id], timeout clamped to 30.
    let chained_batch = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: Some(vec![manual.node_id.clone()]),
            node_refs: None,
            dialers: None,
            profile_id: Some(profile_id.as_str().to_owned()),
            timeout_secs: Some(999),
        },
    )
    .unwrap();
    assert_eq!(chained_batch.timeout_secs, 30);
    assert_eq!(chained_batch.targets.len(), 1);
    assert_eq!(chained_batch.targets[0].dialers, vec![sub_id.clone()]);
    assert_eq!(chained_batch.targets[0].node_revision.len(), 16);
    assert_ne!(
        chained_batch.targets[0].node_revision,
        direct_batch.targets[0].node_revision
    );
    assert_eq!(chained_batch.targets[0].spec.proxies.len(), 2);
    assert_eq!(
        chained_batch.targets[0].spec.proxies[0]["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );

    // 2b. Explicit `dialers: Some(vec![])` overrides the compiled chain to probe direct.
    let override_direct = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: Some(vec![manual.node_id.clone()]),
            node_refs: None,
            dialers: Some(Vec::new()),
            profile_id: Some(profile_id.as_str().to_owned()),
            timeout_secs: Some(10),
        },
    )
    .unwrap();
    assert!(override_direct.targets[0].dialers.is_empty());
    assert_eq!(
        override_direct.targets[0].node_revision,
        direct_batch.targets[0].node_revision
    );
    assert_eq!(override_direct.targets[0].spec.proxies.len(), 1);

    // 2c. Explicit `dialers: Some(vec![sub_id])` probes manual landing through Entry-JP
    //     without requiring profile_id and produces the exact same route revision.
    let override_relay = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: Some(vec![manual.node_id.clone()]),
            node_refs: None,
            dialers: Some(vec![sub_id.clone()]),
            profile_id: None,
            timeout_secs: Some(10),
        },
    )
    .unwrap();
    assert_eq!(override_relay.targets[0].dialers, vec![sub_id.clone()]);
    assert_eq!(
        override_relay.targets[0].node_revision,
        chained_batch.targets[0].node_revision
    );

    // Repeated canonical IDs deduplicate to one target.
    let sub_batch = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: None,
            node_refs: Some(vec![sub_id_ref.clone(), sub_id_ref.clone()]),
            dialers: None,
            profile_id: Some(profile_id.as_str().to_owned()),
            timeout_secs: None,
        },
    )
    .unwrap();
    assert_eq!(sub_batch.timeout_secs, 15);
    assert_eq!(sub_batch.targets.len(), 1);
    assert_eq!(sub_batch.targets[0].node_ref, sub_id_ref);
    assert_eq!(sub_batch.targets[0].node_id, sub_id);
    assert_eq!(
        sub_batch.targets[0].node_revision,
        crate::config::compute_route_revision_from_fps(
            sub_nodes[0].content_fp.as_deref().unwrap(),
            &[],
        )
    );
    assert_eq!(
        sub_batch.targets[0].spec.proxies[0]["server"].as_str(),
        Some("198.51.100.10")
    );
    let injected = super::mcp::prepare_node_probe_batch(
        &backend.profiles,
        &crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: Some(vec![manual.node_id]),
            node_refs: Some(vec![format!(
                "sub:{}:{}",
                profile_id.as_str(),
                chained_batch.targets[0].spec.target_proxy_name
            )]),
            dialers: None,
            profile_id: Some(profile_id.as_str().to_owned()),
            timeout_secs: None,
        },
    );
    assert!(matches!(injected, Err(error) if error.code == ErrorCode::NotFound));
    assert_eq!(sub_batch.targets[0].name, "Entry-JP");
    assert!(sub_batch.targets[0].dialers.is_empty());

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn prepare_route_disambiguates_aliases_isolates_multi_relay_metrics_and_detects_stale_and_sub_id_change()
 {
    let (mut backend, dir) = super::tests::test_backend("p3-prepare-route");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let profile_id = ProfileId::parse("p3_routes").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Routes Sub".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            "mixed-port: 7897\nmode: rule\nproxies:\n  - name: SharedName\n    type: socks5\n    server: 198.51.100.10\n    port: 1080\n    password: sub-a\n  - name: DIRECT\n    type: socks5\n    server: 198.51.100.11\n    port: 1080\n    password: sub-b\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [SharedName, DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();

    let subs = backend
        .profiles
        .subscription_nodes(Some(&profile_id))
        .unwrap();
    let sub_a = subs
        .iter()
        .find(|n| n.name == "SharedName")
        .unwrap()
        .clone();
    let sub_b = subs.iter().find(|n| n.name == "DIRECT").unwrap().clone();

    // Manual landing node with colliding name `SharedName`.
    let landing_req =
        crate::config::parse_proxy_uri("socks5://home:pw1@104.28.41.91:1080#SharedName").unwrap();
    let landing = backend
        .profiles
        .upsert_manual_node(landing_req.into(), None, 100)
        .unwrap();

    let pool = backend.profiles.pool_proxies().unwrap();
    let prepare = |id: &str, dialers: &[String]| {
        super::mcp::prepare_route_from_pool(&pool, id, id.to_owned(), dialers)
    };
    // 1. 2-hop prepare_route: sub_a ("SharedName") -> sub_b ("DIRECT") -> landing ("SharedName").
    //    Must disambiguate colliding names and reserved Mihomo builtin name `"DIRECT"`.
    let route = prepare(
        &landing.node_id,
        &[sub_a.node_id.clone(), sub_b.node_id.clone()],
    )
    .unwrap();
    assert_eq!(route.node_id, landing.node_id);
    assert_eq!(
        route.dialers,
        vec![sub_a.node_id.clone(), sub_b.node_id.clone()]
    );
    assert_eq!(route.node_revision.len(), 16);
    assert_eq!(route.spec.proxies.len(), 3);
    let proxy_names: Vec<&str> = route
        .spec
        .proxies
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    let unique_names: std::collections::HashSet<&str> = proxy_names.iter().copied().collect();
    assert_eq!(unique_names.len(), 3, "every hop must have a unique alias");
    assert!(
        proxy_names
            .iter()
            .all(|name| !name.eq_ignore_ascii_case("DIRECT")),
        "reserved builtin names must be aliased"
    );
    let indexed = crate::mihomo::probe::index_proxies_by_name(&route.spec.proxies).unwrap();
    let closure = crate::mihomo::probe::extract_proxy_chain_closure_by_name(
        &route.spec.target_proxy_name,
        &indexed,
    )
    .unwrap();
    assert_eq!(closure.len(), 3);

    // 2. Reject self-dialer, duplicate dialers, provider dialer, and missing node.
    assert_eq!(
        prepare(&landing.node_id, std::slice::from_ref(&landing.node_id))
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(
        prepare(
            &landing.node_id,
            &[sub_a.node_id.clone(), sub_a.node_id.clone()],
        )
        .unwrap_err()
        .code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(
        prepare(&landing.node_id, &["provider:p3_routes:hk:HK".into()],)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(
        prepare("deadbeef", &[]).unwrap_err().code,
        ErrorCode::NotFound
    );

    // 3. Same landing node stores separate metrics for direct vs relay A vs relay B,
    //    and merges delay + IP on the same `(node_id, dialers, revision)`.
    let direct_route = prepare(&landing.node_id, &[]).unwrap();
    let relay_a_route = prepare(&landing.node_id, std::slice::from_ref(&sub_a.node_id)).unwrap();
    let relay_b_route = prepare(&landing.node_id, std::slice::from_ref(&sub_b.node_id)).unwrap();
    let make_ip = |ip: &str, ts: i64| crate::config::IpFamilyObservation {
        ip: ip.into(),
        country: Some("Japan".into()),
        country_code: Some("JP".into()),
        region: None,
        city: None,
        asn: Some("AS2497".into()),
        org: Some("IIJ".into()),
        ip_type: Some("isp".into()),
        probed_at: ts,
        provider_id: "ipinfo".into(),
    };
    backend
        .profiles
        .record_node_metrics_batch(vec![
            crate::config::NodeMetricsEntry {
                node_id: landing.node_id.clone(),
                dialers: Vec::new(),
                revision: direct_route.node_revision.clone(),
                ipv4: Some(make_ip("104.28.41.91", 1000)),
                ipv6: None,
                delay_ms: None,
                probed_at: 1000,
            },
            crate::config::NodeMetricsEntry {
                node_id: landing.node_id.clone(),
                dialers: vec![sub_a.node_id.clone()],
                revision: relay_a_route.node_revision,
                ipv4: Some(make_ip("203.0.113.10", 1001)),
                ipv6: None,
                delay_ms: Some(42),
                probed_at: 1001,
            },
            crate::config::NodeMetricsEntry {
                node_id: landing.node_id.clone(),
                dialers: vec![sub_b.node_id.clone()],
                revision: relay_b_route.node_revision,
                ipv4: Some(make_ip("203.0.113.11", 1002)),
                ipv6: None,
                delay_ms: Some(88),
                probed_at: 1002,
            },
        ])
        .unwrap();
    backend
        .profiles
        .record_node_metrics_batch(vec![crate::config::NodeMetricsEntry {
            node_id: landing.node_id.clone(),
            dialers: Vec::new(),
            revision: direct_route.node_revision,
            ipv4: None,
            ipv6: None,
            delay_ms: Some(65),
            probed_at: 1005,
        }])
        .unwrap();
    let direct_stored = backend
        .profiles
        .node_metrics()
        .get(&landing.node_id, &[])
        .unwrap();
    assert_eq!(direct_stored.ipv4.as_ref().unwrap().ip, "104.28.41.91");
    assert_eq!(direct_stored.delay_ms, Some(65));
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&landing.node_id, std::slice::from_ref(&sub_a.node_id))
            .unwrap()
            .delay_ms,
        Some(42)
    );
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&landing.node_id, std::slice::from_ref(&sub_b.node_id))
            .unwrap()
            .delay_ms,
        Some(88)
    );

    // A failed direct test must never fall back to the successful relayed measurement.
    let mut direct = direct_stored.clone();
    direct.probed_at += 1;
    direct.delay_ms = None;
    backend
        .profiles
        .save_route_comparison(vec![direct.clone()])
        .unwrap();
    assert!(
        backend
            .profiles
            .node_metrics()
            .get(&landing.node_id, &[])
            .unwrap()
            .delay_ms
            .is_none()
    );
    direct.ipv4 = None;
    direct.probed_at += 1;
    backend
        .profiles
        .save_route_comparison(vec![direct])
        .unwrap();
    let manual = super::mcp::handle_nodes_list(&mut backend, "manual", None, true).unwrap();
    let exit = manual
        .nodes
        .iter()
        .find(|row| row.node_id.as_ref() == Some(&landing.node_id))
        .unwrap();
    assert!(exit.metrics.is_none());
    assert!(exit.delay_ms.is_none());

    // 4. Subscription node_id change in lock.json must NOT mix old cached metrics.
    let sub_a_rev = crate::config::compute_route_revision_from_fps(&sub_a.content_fp, &[]);
    backend
        .profiles
        .record_node_metrics_batch(vec![crate::config::NodeMetricsEntry {
            node_id: sub_a.node_id,
            dialers: Vec::new(),
            revision: sub_a_rev,
            ipv4: Some(make_ip("198.51.100.10", 1010)),
            ipv6: None,
            delay_ms: Some(33),
            probed_at: 1010,
        }])
        .unwrap();
    let listed_before = super::mcp::handle_nodes_list(
        &mut backend,
        "subscription",
        Some(profile_id.as_str()),
        false,
    )
    .unwrap();
    let sub_a_before = listed_before
        .nodes
        .iter()
        .find(|n| n.name == "SharedName")
        .unwrap();
    assert_eq!(sub_a_before.delay_ms, Some(33));
    assert!(sub_a_before.metrics.is_some());

    let lock_path = backend
        .config
        .paths()
        .profile_lock_file(profile_id.as_str());
    let mut lock = crate::config::lock::load_profile_lock(&lock_path)
        .unwrap()
        .unwrap();
    lock.node_ids
        .insert("SharedName".to_owned(), "99998888".to_owned());
    fs::write(&lock_path, serde_json::to_vec(&lock).unwrap()).unwrap();

    let listed_after = super::mcp::handle_nodes_list(
        &mut backend,
        "subscription",
        Some(profile_id.as_str()),
        false,
    )
    .unwrap();
    let sub_a_after = listed_after
        .nodes
        .iter()
        .find(|n| n.name == "SharedName")
        .unwrap();
    assert_eq!(sub_a_after.node_id.as_deref(), Some("99998888"));
    assert!(
        sub_a_after.metrics.is_none(),
        "subscription node with rotated node_id must never inherit metrics from old ID"
    );
    assert!(sub_a_after.delay_ms.is_none());

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn phase4_upsert_manual_node_tags_json_omitted_empty_and_non_empty_semantics() {
    let omitted: AppCommand = serde_json::from_str(
        r#"{"type":"upsert_manual_node","node_id":"nd_1","display_name":"A"}"#,
    )
    .unwrap();
    assert!(matches!(
        omitted,
        AppCommand::UpsertManualNode { tags: None, .. }
    ));

    let empty: AppCommand =
        serde_json::from_str(r#"{"type":"upsert_manual_node","node_id":"nd_1","tags":[]}"#)
            .unwrap();
    assert!(matches!(
        empty,
        AppCommand::UpsertManualNode {
            tags: Some(ref t),
            ..
        } if t.is_empty()
    ));

    let non_empty: AppCommand = serde_json::from_str(
        r#"{"type":"upsert_manual_node","node_id":"nd_1","tags":["us","home"]}"#,
    )
    .unwrap();
    assert!(matches!(
        non_empty,
        AppCommand::UpsertManualNode {
            tags: Some(ref t),
            ..
        } if t == &["us", "home"]
    ));

    let (mut backend, dir) = super::tests::test_backend("p4-tags-option");
    let created = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Tag Node".into()),
            tags: Some(vec!["residential".into(), "us".into()]),
            uri: Some("socks5://u:p@198.51.100.77:1080#Tag".into()),
            yaml: None,
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(created) = created.output else {
        panic!("expected ManualNodeUpserted");
    };
    let node_id = created.node_id.clone();
    assert_eq!(
        created.node["tags"],
        serde_json::json!(["residential", "us"])
    );

    // Updating with tags: None MUST preserve existing tags.
    let kept = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: Some(node_id.clone()),
            display_name: Some("Tag Node Renamed".into()),
            tags: None,
            uri: None,
            yaml: None,
            proxy: None,
            expected_revision: Some(created.revision),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(kept) = kept.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert_eq!(kept.node["tags"], serde_json::json!(["residential", "us"]));

    // Updating with tags: Some(vec![]) MUST explicitly clear tags.
    let cleared = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: Some(node_id),
            display_name: None,
            tags: Some(Vec::new()),
            uri: None,
            yaml: None,
            proxy: None,
            expected_revision: Some(kept.revision),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(cleared) = cleared.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert_eq!(cleared.node["tags"], serde_json::json!([]));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn phase4_active_composed_transaction_rolls_back_disk_manifest_and_core_on_reload_failure() {
    struct FakeCore {
        validated: Option<Vec<u8>>,
        fail_first_apply: bool,
        fail_second_apply: bool,
        apply_calls: usize,
        health_calls: usize,
    }

    impl crate::application::CoreControl for FakeCore {
        fn validate_candidate(&mut self, path: &std::path::Path) -> Result<(), AppError> {
            let bytes = fs::read(path).unwrap();
            let yaml: serde_yaml::Value = serde_yaml::from_slice(&bytes).unwrap();
            assert_eq!(yaml["script_name"], "Composed V2");
            assert!(self.validated.replace(bytes).is_none(), "validated twice");
            Ok(())
        }

        fn apply_config(&mut self, path: &std::path::Path) -> Result<(), AppError> {
            self.apply_calls += 1;
            if self.apply_calls == 1 {
                assert_eq!(self.validated.as_ref().unwrap(), &fs::read(path).unwrap());
            }
            if (self.apply_calls == 1 && self.fail_first_apply)
                || (self.apply_calls >= 2 && self.fail_second_apply)
            {
                Err(AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("apply failed on call {}", self.apply_calls),
                ))
            } else {
                Ok(())
            }
        }

        fn start(&mut self) -> Result<(), AppError> {
            Ok(())
        }

        fn stop(&mut self) -> Result<(), AppError> {
            Ok(())
        }

        fn health(&mut self) -> Result<(), AppError> {
            self.health_calls += 1;
            Ok(())
        }
    }

    let (mut backend, dir) = super::tests::test_backend("p4-composed-rollback");
    let created = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Orig-Exit".into()),
            tags: None,
            uri: Some("socks5://u:p@198.51.100.88:1080#Orig".into()),
            yaml: None,
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(created) = created.output else {
        panic!("expected ManualNodeUpserted");
    };
    let recipe_v1 = crate::domain::ComposedRecipe {
        nodes: vec![crate::domain::ComposedNode {
            node_id: created.node_id.clone(),
            alias: Some("V1-Exit".into()),
            dialer: None,
        }],
        ..Default::default()
    };
    let composed = backend
        .execute_profile(AppCommand::ComposeProfile {
            id: None,
            name: "Composed V1".into(),
            recipe: Box::new(recipe_v1.clone()),
        })
        .unwrap();
    let AppCommandOutput::ComposedProfile(composed) = composed.output else {
        panic!("expected ComposedProfile");
    };
    let id = composed.id.clone();
    backend.profiles.select(&id).unwrap();
    let source = "function main(c, name) { c.script_name = name; return c; }";
    backend
        .profiles
        .set_script(
            Some(&id),
            &crate::script::ProfileScript {
                draft: source.into(),
                active: Some(source.into()),
                ..Default::default()
            },
        )
        .unwrap();
    let runtime_path = backend
        .profiles
        .materialize_runtime(&id, backend.config.controller, &backend.config.secret)
        .unwrap();

    let source_path = dir.join("profiles").join(id.as_str()).join("source.yaml");
    let lock_path = dir.join("profiles").join(id.as_str()).join("lock.json");
    let prev_path = dir.join("profiles").join(id.as_str()).join("previous.yaml");
    let orig_source = fs::read(&source_path).unwrap();
    let orig_lock = fs::read(&lock_path).unwrap();
    let orig_runtime = fs::read(&runtime_path).unwrap();
    assert!(!prev_path.exists());

    let recipe_v2 = crate::domain::ComposedRecipe {
        nodes: vec![crate::domain::ComposedNode {
            node_id: created.node_id.clone(),
            alias: Some("V2-Exit".into()),
            dialer: None,
        }],
        ..Default::default()
    };
    let out_v2 = crate::config::compose_profile_yaml(
        &recipe_v2,
        backend.profiles.nodes(),
        &backend.profiles,
    )
    .unwrap();

    // 1) Reload failure after persist MUST restore source.yaml, lock.json, previous.yaml (deleted),
    //    runtime YAML, manifest profile metadata, AND re-apply the old runtime to core.
    let mut failing_core = FakeCore {
        validated: None,
        fail_first_apply: true,
        fail_second_apply: false,
        apply_calls: 0,
        health_calls: 0,
    };
    let err = Backend::commit_active_composed_transaction(
        &mut backend.profiles,
        &mut failing_core,
        &id,
        "Composed V2",
        &out_v2.yaml,
        &backend.config,
        |profiles| {
            profiles.persist_composed_profile(
                id.clone(),
                "Composed V2".into(),
                recipe_v2.clone(),
                out_v2.clone(),
                999,
            )
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::CoreUnavailable);
    assert_eq!(
        failing_core.apply_calls, 2,
        "must re-apply restored runtime"
    );
    assert_eq!(
        failing_core.health_calls, 1,
        "must check core health on recovery"
    );
    assert_eq!(fs::read(&source_path).unwrap(), orig_source);
    assert_eq!(fs::read(&lock_path).unwrap(), orig_lock);
    assert_eq!(fs::read(&runtime_path).unwrap(), orig_runtime);
    assert!(
        !prev_path.exists(),
        "previous.yaml must be removed on rollback"
    );
    let manifest_profile = backend.profiles.list().iter().find(|p| p.id == id).unwrap();
    assert_eq!(manifest_profile.name, "Composed V1");
    assert_eq!(backend.profiles.composed_recipe(&id).unwrap(), recipe_v1);

    // 2) If core recovery itself fails, the error MUST explicitly report the recovery failure.
    let mut double_fail = FakeCore {
        validated: None,
        fail_first_apply: true,
        fail_second_apply: true,
        apply_calls: 0,
        health_calls: 0,
    };
    let err = Backend::commit_active_composed_transaction(
        &mut backend.profiles,
        &mut double_fail,
        &id,
        "Composed V2",
        &out_v2.yaml,
        &backend.config,
        |profiles| {
            profiles.persist_composed_profile(
                id.clone(),
                "Composed V2".into(),
                recipe_v2.clone(),
                out_v2.clone(),
                1000,
            )
        },
    )
    .unwrap_err();
    assert!(
        err.message.contains("rollback recovery also failed"),
        "recovery failure must be explicitly surfaced: {}",
        err.message
    );
    assert_eq!(fs::read(&source_path).unwrap(), orig_source);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn manual_node_yaml_batch_import_ui_and_mcp_atomic_revision_undo_and_guards() {
    let (mut backend, dir) = super::tests::test_backend("yaml-batch-import");
    let socket = unique_sock("yaml-batch-import");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. UI entry: bare YAML list (including duplicate content + indented lines) imports atomically
    //    with a single revision bump and preserves independent node IDs and redacts secrets.
    let bare_yaml = "
  - name: Batch-Dup
    type: socks5
    server: 198.51.100.10
    port: 1080
    username: alice
    password: secret-ui-batch-password
  - name: Batch-Dup
    type: socks5
    server: 198.51.100.10
    port: 1080
    username: alice
    password: secret-ui-batch-password
  - type: vless
    server: jp.example.com
    port: 443
    uuid: 550e8400-e29b-41d4-a716-446655440010
";
    let ui_batch = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: None,
            tags: Some(vec!["residential".into(), "batch".into()]),
            uri: None,
            yaml: Some(bare_yaml.into()),
            proxy: None,
            expected_revision: Some(0),
        })
        .unwrap();
    assert_eq!(ui_batch.summary, "Imported 3 manual nodes");
    let AppCommandOutput::ManualNodeUpserted(ui_out) = ui_batch.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert!(ui_out.created);
    assert_eq!(ui_out.revision, 1);
    assert_eq!(ui_out.count, 3);
    assert_eq!(ui_out.node_ids.len(), 3);
    assert_eq!(ui_out.nodes.len(), 3);
    assert_eq!(ui_out.node_id, ui_out.node_ids[0]);
    assert_ne!(ui_out.node_ids[0], ui_out.node_ids[1]);
    assert_ne!(ui_out.node_ids[0], ui_out.node_ids[2]);
    assert_eq!(ui_out.nodes[0]["effective_name"], "Batch-Dup");
    assert_eq!(ui_out.nodes[1]["effective_name"], "Batch-Dup");
    assert_eq!(ui_out.nodes[0]["content_fp"], ui_out.nodes[1]["content_fp"]);
    assert_eq!(
        ui_out.nodes[2]["effective_name"],
        "VLESS · jp.example.com:443"
    );
    assert_eq!(
        ui_out.nodes[0]["tags"],
        serde_json::json!(["residential", "batch"])
    );
    assert_eq!(
        ui_out.nodes[2]["tags"],
        serde_json::json!(["residential", "batch"])
    );
    let ui_out_json = serde_json::to_string(&ui_out).unwrap();
    assert!(!ui_out_json.contains("secret-ui-batch-password"));
    assert_eq!(backend.profiles.nodes().list().len(), 3);

    // 2. Guards on UI entry:
    //    (a) Existing node_id cannot be batch-overwritten.
    let existing_id = ui_out.node_ids[0].clone();
    let overwrite_err = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: Some(existing_id.clone()),
            display_name: None,
            tags: None,
            uri: None,
            yaml: Some(bare_yaml.into()),
            proxy: None,
            expected_revision: Some(1),
        })
        .unwrap_err();
    assert_eq!(overwrite_err.code, ErrorCode::InvalidInput);
    assert_eq!(backend.profiles.nodes().revision(), 1);
    assert_eq!(backend.profiles.nodes().list().len(), 3);

    //    (b) Non-empty display_name must not be silently applied to a multi-entry YAML batch.
    let shared_name_err = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Same-Name".into()),
            tags: None,
            uri: None,
            yaml: Some(bare_yaml.into()),
            proxy: None,
            expected_revision: Some(1),
        })
        .unwrap_err();
    assert_eq!(shared_name_err.code, ErrorCode::InvalidInput);
    assert_eq!(backend.profiles.nodes().revision(), 1);
    assert_eq!(backend.profiles.nodes().list().len(), 3);

    //    (c) Partial invalid YAML batch (entry #1 invalid port) writes nothing and keeps revision.
    let partial_bad_yaml = "\
proxies:
  - name: Good-One
    type: socks5
    server: 198.51.100.20
    port: 1080
  - name: Bad-Port
    type: socks5
    server: 198.51.100.21
    port: 0
";
    let partial_err = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: None,
            tags: None,
            uri: None,
            yaml: Some(partial_bad_yaml.into()),
            proxy: None,
            expected_revision: Some(1),
        })
        .unwrap_err();
    assert_eq!(partial_err.code, ErrorCode::ValidationFailed);
    assert_eq!(backend.profiles.nodes().revision(), 1);
    assert_eq!(backend.profiles.nodes().list().len(), 3);

    //    (d) Single-node update with existing node_id + single-entry YAML still works in place.
    let single_update = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: Some(existing_id.clone()),
            display_name: Some("Batch-Dup-Updated".into()),
            tags: None,
            uri: None,
            yaml: Some(
                "proxies:\n  - type: socks5\n    server: 198.51.100.10\n    port: 1080\n    username: alice\n    password: rotated-single-pass\n"
                    .into(),
            ),
            proxy: None,
            expected_revision: Some(1),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(updated_out) = single_update.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert!(!updated_out.created);
    assert_eq!(updated_out.count, 1);
    assert_eq!(updated_out.node_id, existing_id);
    assert_eq!(updated_out.node_ids, vec![existing_id.clone()]);
    assert_eq!(updated_out.revision, 2);
    assert_eq!(updated_out.node["effective_name"], "Batch-Dup-Updated");
    assert_eq!(backend.profiles.nodes().list().len(), 3);

    // 3. MCP entry: `proxies:` list imports atomically with 1 revision bump and 1 Undo snapshot
    //    that reverts the entire batch in a single verge_revert_last_change call.
    let mcp_proxies_yaml = "\
proxies:
  - name: MCP-Node-A
    type: ss
    server: 203.0.113.10
    port: 8388
    cipher: aes-256-gcm
    password: secret-mcp-ss-password
  - name: MCP-Node-B
    type: socks5
    server: 203.0.113.11
    port: 1080
    username: bob
    password: secret-mcp-socks-password
";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: None,
                tags: Some(vec!["mcp".into()]),
                uri: None,
                yaml: Some(mcp_proxies_yaml.into()),
                proxy: None,
                expected_revision: Some(2),
            },
            reply: tx,
        },
    );
    let mcp_batch = rx.blocking_recv().unwrap().unwrap();
    assert!(mcp_batch.created);
    assert_eq!(mcp_batch.count, 2);
    assert_eq!(mcp_batch.node_ids.len(), 2);
    assert_eq!(mcp_batch.nodes.len(), 2);
    assert_eq!(mcp_batch.revision, 3);
    assert!(mcp_batch.undo_snapshot_id.is_some());
    let mcp_batch_json = serde_json::to_string(&mcp_batch).unwrap();
    assert!(!mcp_batch_json.contains("secret-mcp-ss-password"));
    assert!(!mcp_batch_json.contains("secret-mcp-socks-password"));
    assert_eq!(backend.profiles.nodes().list().len(), 5);

    // 4. MCP entry guards:
    //    (a) Agent dangerous key on entry #1 rejects whole batch with PermissionDenied.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: None,
                tags: None,
                uri: None,
                yaml: Some(
                    "- name: Safe\n  type: socks5\n  server: 203.0.113.30\n  port: 1080\n- name: Evil\n  type: socks5\n  server: 203.0.113.31\n  port: 1080\n  mixed-port: 7890\n"
                        .into(),
                ),
                proxy: None,
                expected_revision: Some(3),
            },
            reply: tx,
        },
    );
    let perm_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(perm_err.code, ErrorCode::PermissionDenied);
    assert_eq!(backend.profiles.nodes().revision(), 3);
    assert_eq!(backend.profiles.nodes().list().len(), 5);

    //    (b) Unresolved [REDACTED] in entry #1 rejects whole batch with ValidationFailed.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: None,
                tags: None,
                uri: None,
                yaml: Some(
                    "- name: Real\n  type: socks5\n  server: 203.0.113.40\n  port: 1080\n  password: ok\n- name: Redacted\n  type: socks5\n  server: 203.0.113.41\n  port: 1080\n  password: \"[REDACTED]\"\n"
                        .into(),
                ),
                proxy: None,
                expected_revision: Some(3),
            },
            reply: tx,
        },
    );
    let redact_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(redact_err.code, ErrorCode::ValidationFailed);
    assert_eq!(backend.profiles.nodes().revision(), 3);
    assert_eq!(backend.profiles.nodes().list().len(), 5);

    //    (c) MCP batch with node_id or non-empty display_name rejected with InvalidInput.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(existing_id),
                display_name: None,
                tags: None,
                uri: None,
                yaml: Some(mcp_proxies_yaml.into()),
                proxy: None,
                expected_revision: Some(3),
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("No-Broadcast-Name".into()),
                tags: None,
                uri: None,
                yaml: Some(mcp_proxies_yaml.into()),
                proxy: None,
                expected_revision: Some(3),
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );
    assert_eq!(backend.profiles.nodes().revision(), 3);
    assert_eq!(backend.profiles.nodes().list().len(), 5);

    // 5. Single Undo reverts BOTH MCP batch-imported nodes back to the 3 pre-batch nodes.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: mcp_batch.undo_snapshot_id.clone(),
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert_eq!(reverted.change_kind, "node_pool");
    assert_eq!(backend.profiles.nodes().list().len(), 3);
    assert!(
        backend
            .profiles
            .nodes()
            .get(&mcp_batch.node_ids[0])
            .is_none()
    );
    assert!(
        backend
            .profiles
            .nodes()
            .get(&mcp_batch.node_ids[1])
            .is_none()
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn prepare_node_delay_batch_handles_manual_without_profile_sub_name_disambiguation_dialer_chain_and_providers()
 {
    let (mut backend, dir) = super::tests::test_backend("node-delay-prep");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    // 1. No active profile + core offline: standalone manual node still prepares cleanly.
    assert!(backend.profiles.selected().is_none());
    let imported =
        crate::config::parse_proxy_uri("socks5://user:pass@104.28.41.91:1080?udp=true#US%20Home")
            .unwrap();
    let manual = backend
        .profiles
        .upsert_manual_node(imported.into(), None, 100)
        .unwrap();
    let manual_ref = format!("manual:{}", manual.node_id);

    let manual_only = super::mcp::prepare_node_delay_batch(
        &backend.profiles,
        std::slice::from_ref(&manual_ref),
        "https://www.gstatic.com/generate_204",
        5_000,
        false,
    )
    .unwrap();
    assert_eq!(manual_only.requested_count, 1);
    assert_eq!(manual_only.ephemeral_targets.len(), 1);
    assert!(manual_only.provider_targets.is_empty());
    assert!(manual_only.immediate_errors.is_empty());
    assert_eq!(manual_only.ephemeral_targets[0].spec.id, manual_ref);
    assert_eq!(manual_only.ephemeral_targets[0].spec.proxies.len(), 1);
    assert!(manual_only.ephemeral_targets[0].dialers.is_empty());

    // 2. Import a local profile (still NOT selected!) containing:
    //    - Dup-A & Dup-B with identical endpoint/credentials (identical content_fp),
    //      where Dup-B chains through Entry-JP via dialer-proxy;
    //    - Group-Chain pointing its dialer-proxy at proxy-group `Proxy` (must reject).
    let profile_id = ProfileId::parse("p_delay").unwrap();
    let profile_yaml = "\
mixed-port: 7897
mode: rule
proxies:
  - name: Entry-JP
    type: socks5
    server: 198.51.100.10
    port: 1080
    password: entry-secret
  - name: Dup-A
    type: socks5
    server: 198.51.100.20
    port: 1080
    password: same-secret
  - name: Dup-B
    type: socks5
    server: 198.51.100.20
    port: 1080
    password: same-secret
    dialer_proxy: Entry-JP
  - name: Group-Chain
    type: socks5
    server: 198.51.100.30
    port: 1080
    dialer-proxy: Proxy
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Entry-JP, Dup-A, DIRECT]
rules:
  - MATCH,Proxy
";
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: profile_id.clone(),
                name: "Delay Test Profile".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            profile_yaml,
        )
        .unwrap();
    assert!(backend.profiles.selected().is_none());

    let rows = backend
        .profiles
        .subscription_nodes(Some(&profile_id))
        .unwrap();
    let entry_jp = rows.iter().find(|node| node.name == "Entry-JP").unwrap();
    let a = rows.iter().find(|node| node.name == "Dup-A").unwrap();
    let b = rows.iter().find(|node| node.name == "Dup-B").unwrap();
    assert_eq!(a.content_fp, b.content_fp);
    assert_ne!(a.node_ref, b.node_ref);
    let sub_a_ref = a.node_ref.clone();
    let sub_b_ref = b.node_ref.clone();
    let sub_group_ref = rows
        .iter()
        .find(|node| node.name == "Group-Chain")
        .unwrap()
        .node_ref
        .clone();
    let provider_ref = format!("provider:{}:hk-prov:HK:01", profile_id.as_str());

    // Offline mixed batch: manual + Dup-A + Dup-B succeed as ephemeral targets, while
    // Group-Chain and offline provider land in immediate_errors without aborting the batch.
    let mixed_offline = super::mcp::prepare_node_delay_batch(
        &backend.profiles,
        &[
            manual_ref.clone(),
            sub_a_ref.clone(),
            sub_b_ref.clone(),
            sub_group_ref.clone(),
            provider_ref.clone(),
            sub_a_ref.clone(), // duplicate ref deduplicated
        ],
        "https://www.gstatic.com/generate_204",
        4_000,
        false,
    )
    .unwrap();
    assert_eq!(mixed_offline.requested_count, 5);
    assert_eq!(mixed_offline.ephemeral_targets.len(), 3);
    assert!(mixed_offline.provider_targets.is_empty());
    assert_eq!(mixed_offline.immediate_errors.len(), 2);

    let target_a = mixed_offline
        .ephemeral_targets
        .iter()
        .find(|t| t.spec.id == sub_a_ref)
        .expect("Dup-A prepared");
    assert_eq!(target_a.spec.target_proxy_name, "Dup-A");
    assert_eq!(target_a.spec.proxies.len(), 1);
    assert!(target_a.dialers.is_empty());

    let target_b = mixed_offline
        .ephemeral_targets
        .iter()
        .find(|t| t.spec.id == sub_b_ref)
        .expect("Dup-B prepared");
    assert_eq!(target_b.spec.target_proxy_name, "Dup-B");
    assert_eq!(target_b.spec.proxies.len(), 2);
    assert_eq!(target_b.dialers, vec![entry_jp.node_id.clone()]);
    assert_eq!(
        target_b.spec.proxies[0]["dialer-proxy"].as_str(),
        Some("Entry-JP")
    );

    let group_err = mixed_offline
        .immediate_errors
        .iter()
        .find(|e| e.node_ref == sub_group_ref)
        .expect("group dialer error");
    assert_eq!(
        group_err.error.as_ref().unwrap().code,
        ErrorCode::ValidationFailed
    );
    let prov_offline_err = mixed_offline
        .immediate_errors
        .iter()
        .find(|e| e.node_ref == provider_ref)
        .expect("offline provider error");
    assert_eq!(
        prov_offline_err.error.as_ref().unwrap().code,
        ErrorCode::CoreUnavailable
    );

    // 3. Provider with core running but profile inactive -> Conflict in immediate_errors.
    let prov_inactive = super::mcp::prepare_node_delay_batch(
        &backend.profiles,
        std::slice::from_ref(&provider_ref),
        "https://www.gstatic.com/generate_204",
        5_000,
        true,
    )
    .unwrap();
    assert!(prov_inactive.provider_targets.is_empty());
    assert_eq!(prov_inactive.immediate_errors.len(), 1);
    assert_eq!(
        prov_inactive.immediate_errors[0]
            .error
            .as_ref()
            .unwrap()
            .code,
        ErrorCode::Conflict
    );

    // 4. Select profile -> provider target prepares with colons preserved in proxy name.
    backend.profiles.select(&profile_id).unwrap();
    let prov_active = super::mcp::prepare_node_delay_batch(
        &backend.profiles,
        std::slice::from_ref(&provider_ref),
        "https://www.gstatic.com/generate_204",
        5_000,
        true,
    )
    .unwrap();
    assert_eq!(prov_active.provider_targets.len(), 1);
    assert_eq!(prov_active.provider_targets[0].node_ref, provider_ref);
    assert_eq!(prov_active.provider_targets[0].provider, "hk-prov");
    assert_eq!(prov_active.provider_targets[0].proxy, "HK:01");

    // 5. Batch limit, empty input, and timeout validation.
    let too_many: Vec<String> = (0..=super::mcp::MAX_NODE_DELAY_BATCH)
        .map(|i| format!("manual:nd_{i}"))
        .collect();
    assert_eq!(
        super::mcp::prepare_node_delay_batch(
            &backend.profiles,
            &too_many,
            "https://www.gstatic.com/generate_204",
            5_000,
            false,
        )
        .unwrap_err()
        .code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(
        super::mcp::prepare_node_delay_batch(
            &backend.profiles,
            &[],
            "https://www.gstatic.com/generate_204",
            5_000,
            false,
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidInput
    );
    assert_eq!(
        super::mcp::prepare_node_delay_batch(
            &backend.profiles,
            std::slice::from_ref(&manual_ref),
            "https://www.gstatic.com/generate_204",
            0,
            false,
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidInput
    );

    // 6. Production profile YAML / proxy-groups remain completely untouched.
    assert_eq!(backend.profiles.yaml(&profile_id).unwrap(), profile_yaml);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn node_delay_concurrency_guard_provider_batch_bounds_and_offline_execute() {
    // 1. Concurrency slot guard caps active jobs at MAX_CONCURRENT_NODE_DELAY_JOBS.
    let counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut guards = Vec::new();
    for _ in 0..super::MAX_CONCURRENT_NODE_DELAY_JOBS {
        guards.push(super::try_acquire_node_delay_slot(&counter).unwrap());
    }
    assert_eq!(
        super::try_acquire_node_delay_slot(&counter)
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    guards.pop();
    assert!(super::try_acquire_node_delay_slot(&counter).is_ok());
    drop(guards);
    assert_eq!(counter.load(Ordering::Acquire), 0);

    // 2. Provider delay batch bounds worker concurrency and preserves exact output order.
    let targets: Vec<super::mcp::PreparedProviderDelayTarget> = (0..7)
        .map(|idx| super::mcp::PreparedProviderDelayTarget {
            node_ref: format!("provider:p1:hk:HK-{idx}"),
            provider: "hk".into(),
            proxy: format!("HK-{idx}"),
        })
        .collect();
    let active = std::sync::atomic::AtomicUsize::new(0);
    let max_active = std::sync::atomic::AtomicUsize::new(0);
    let results = super::run_provider_delay_batch(
        &targets,
        crate::mihomo::probe::MAX_CONCURRENT_PROBE_REQUESTS,
        |target| {
            let now = active.fetch_add(1, Ordering::AcqRel) + 1;
            max_active.fetch_max(now, Ordering::AcqRel);
            thread::sleep(Duration::from_millis(10));
            active.fetch_sub(1, Ordering::AcqRel);
            target.node_ref.clone()
        },
    );
    assert!(
        max_active.load(Ordering::Acquire) <= crate::mihomo::probe::MAX_CONCURRENT_PROBE_REQUESTS
    );
    assert_eq!(
        results,
        targets
            .iter()
            .map(|t| t.node_ref.clone())
            .collect::<Vec<_>>()
    );

    // 3. execute_profile(AppCommand::TestNodeDelay) returns NodeDelayStarted and streams
    //    DaemonEvent::NodeDelayCompleted even when no profile is active and core is offline.
    let (mut backend, dir) = super::tests::test_backend("node-delay-exec");
    let (event_tx, event_rx) = mpsc::channel();
    backend.event_tx = Some(event_tx);

    let result = backend
        .execute_profile(AppCommand::TestNodeDelay {
            node_refs: vec!["provider:p1:hk:HK-01".into()],
            url: "https://www.gstatic.com/generate_204".into(),
            timeout_ms: 5_000,
        })
        .unwrap();
    assert!(matches!(
        result.output,
        AppCommandOutput::NodeDelayStarted { requested: 1, .. }
    ));

    let event = event_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("NodeDelayCompleted event delivered");
    match event {
        DaemonEvent::NodeDelayCompleted { items, .. } => {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].node_ref, "provider:p1:hk:HK-01");
            assert_eq!(items[0].delay_ms, None);
            assert_eq!(
                items[0].error.as_ref().unwrap().code,
                ErrorCode::CoreUnavailable
            );
        }
        _ => panic!("expected NodeDelayCompleted"),
    }

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn node_pool_upsert_and_undo_skip_core_and_affected_profile_validation() {
    let (mut backend, dir) = super::tests::test_backend("node-upsert-no-reload");
    // Validator always fails: any core/offline validation call would reject the save or undo.
    backend.config.binary = super::tests::test_validator_binary(&dir, false);
    let socket = unique_sock("node-upsert-no-reload");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: pick_free_port(),
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    let main_id = ProfileId::parse("main").unwrap();
    let main_yaml = r#"mode: rule
proxies:
  - name: Static-JP
    type: ss
    server: 198.51.100.5
    port: 8388
    cipher: aes-128-gcm
    password: static-secret
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Static-JP, DIRECT]
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: main_id.clone(),
                name: "Main".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            main_yaml,
        )
        .unwrap();
    backend.profiles.select(&main_id).unwrap();

    let broken_id = ProfileId::parse("broken").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile {
                id: broken_id.clone(),
                name: "Broken".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            main_yaml,
        )
        .unwrap();

    let created = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Exit-A".into()),
            tags: Some(vec!["home".into()]),
            uri: Some("socks5://u:p@198.51.100.10:1080#Exit-A".into()),
            yaml: None,
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(created) = created.output else {
        panic!("expected ManualNodeUpserted");
    };
    let node_id = created.node_id.clone();

    let ref_pipeline = format!(
        "version: 1\nsteps:\n  - id: add-node\n    name: Add Node\n    op: proxy-node\n    with:\n      target:\n        node-id: '{node_id}'\n"
    );
    backend
        .profiles
        .set_profile_merge_yaml(&main_id, &ref_pipeline)
        .unwrap();
    backend
        .profiles
        .set_profile_merge_yaml(&broken_id, &ref_pipeline)
        .unwrap();
    // Corrupt the non-active referencing profile on disk so compiling it would fail.
    fs::write(
        dir.join("profiles").join("broken").join("source.yaml"),
        "proxies: [invalid",
    )
    .unwrap();

    // 1. In-place manual node update via UI command succeeds without invoking validator/core
    //    or rejecting due to the broken referencing profile; next compilation reads new value.
    let updated = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: Some(node_id.clone()),
            display_name: Some("Exit-B".into()),
            tags: Some(vec!["home".into(), "v2".into()]),
            uri: None,
            yaml: Some(
                "name: Exit-B\ntype: socks5\nserver: 198.51.100.20\nport: 1080\nusername: u\npassword: p2\n"
                    .into(),
            ),
            proxy: None,
            expected_revision: Some(created.revision),
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(updated) = updated.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert_eq!(updated.node_id, node_id);
    assert!(!updated.reloaded_core);
    let compiled_v2 = backend.profiles.merged_yaml(&main_id).unwrap();
    assert!(compiled_v2.contains("Exit-B"));
    assert!(compiled_v2.contains("198.51.100.20"));
    assert!(!compiled_v2.contains("198.51.100.10"));

    // 2. MCP node upsert and Undo revert both skip core validation/reload consistently.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: Some(node_id.clone()),
                display_name: Some("Exit-C".into()),
                tags: None,
                uri: None,
                yaml: Some(
                    "name: Exit-C\ntype: socks5\nserver: 198.51.100.30\nport: 1080\nusername: u\npassword: p3\n"
                        .into(),
                ),
                proxy: None,
                expected_revision: Some(updated.revision),
            },
            reply: tx,
        },
    );
    let mcp_updated = rx.blocking_recv().unwrap().unwrap();
    assert!(!mcp_updated.reloaded_core);
    assert_eq!(mcp_updated.node_id, node_id);
    assert!(
        backend
            .profiles
            .merged_yaml(&main_id)
            .unwrap()
            .contains("198.51.100.30")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: mcp_updated.undo_snapshot_id,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert!(!reverted.summary.contains("Mihomo reloaded"));
    let compiled_reverted = backend.profiles.merged_yaml(&main_id).unwrap();
    assert!(compiled_reverted.contains("Exit-B"));
    assert!(compiled_reverted.contains("198.51.100.20"));
    assert!(!compiled_reverted.contains("198.51.100.30"));

    // 3. COW save (node_id: None) creates an independent manual copy without touching source.yaml.
    let cow = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Static-JP Copy".into()),
            tags: Some(vec!["cow".into()]),
            uri: None,
            yaml: Some(
                "name: Static-JP Copy\ntype: ss\nserver: 198.51.100.5\nport: 8388\ncipher: aes-128-gcm\npassword: static-secret\n"
                    .into(),
            ),
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(cow) = cow.output else {
        panic!("expected ManualNodeUpserted");
    };
    assert!(cow.created);
    assert!(!cow.reloaded_core);
    assert_ne!(cow.node_id, node_id);
    assert_eq!(backend.profiles.yaml(&main_id).unwrap(), main_yaml);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn composed_profile_verge_merge_enforces_agent_guard_and_redacts_output() {
    let (mut backend, dir) = super::tests::test_backend("composed-verge-merge-guard");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);

    let manual = backend
        .profiles
        .upsert_manual_node(
            crate::config::parse_proxy_uri(
                "socks5://home_u:home-pass@104.28.41.91:1080?udp=true#US%20Home",
            )
            .unwrap()
            .into(),
            None,
            100,
        )
        .unwrap();

    let base_recipe = crate::domain::ComposedRecipe {
        nodes: vec![crate::domain::ComposedNode {
            node_id: manual.node_id,
            alias: Some("Home-Exit".into()),
            dialer: None,
        }],
        ..Default::default()
    };

    let agent_ctx = CommandContext {
        actor: CommandActor::Agent,
        approval: Some(CommandApproval {
            max_risk: crate::domain::CommandRisk::Destructive,
        }),
    };
    let ui_ctx = CommandContext {
        actor: CommandActor::UserInterface,
        approval: Some(CommandApproval {
            max_risk: crate::domain::CommandRisk::Destructive,
        }),
    };

    // 1) Agent/MCP ComposeProfile MUST reject tunnels and all non-allowlisted keys in verge-merge.
    for blocked in [
        "tunnels",
        "dns",
        "tun",
        "listeners",
        "external-controller",
        "secret",
        "mixed-port",
        "sniffer",
        "hosts",
        "geox-url",
    ] {
        let mut merge = serde_json::Map::new();
        merge.insert(blocked.to_owned(), serde_json::json!(true));
        let mut blocked_recipe = base_recipe.clone();
        blocked_recipe.verge_merge = Some(merge);
        let err = backend
            .execute_profile_with_context(
                AppCommand::ComposeProfile {
                    id: None,
                    name: "Blocked Agent".into(),
                    recipe: Box::new(blocked_recipe),
                },
                agent_ctx,
            )
            .unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::PermissionDenied,
            "agent ComposeProfile must block '{blocked}'"
        );
    }

    // 1b) Both Agent and UserInterface MUST reject YAML merge directive `<<`.
    let mut yaml_merge_map = serde_json::Map::new();
    yaml_merge_map.insert(
        "<<".into(),
        serde_json::json!({ "dns": { "enable": true } }),
    );
    let mut merge_key_recipe = base_recipe.clone();
    merge_key_recipe.verge_merge = Some(yaml_merge_map);
    for ctx in [agent_ctx, ui_ctx] {
        let err = backend
            .execute_profile_with_context(
                AppCommand::ComposeProfile {
                    id: None,
                    name: "Blocked Merge Key".into(),
                    recipe: Box::new(merge_key_recipe.clone()),
                },
                ctx,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }

    // 2) UserInterface ComposeProfile allows user-side dns:, sniffer:, authentication:, tunnels:, and geox-url:.
    let user_merge = crate::config::parse_composed_verge_merge_yaml(
        r#"
dns:
  enable: true
  nameserver:
    - 1.1.1.1
authentication:
  - "desktop:deskpass"
tunnels:
  - "tcp,127.0.0.1:6553,1.1.1.1:53,Proxy"
sniffer:
  enable: true
tcp-concurrent: true
geox-url:
  geoip: "https://private.cdn.example.test/secret-path-token-1/geoip.dat"
  geosite: "https://private.cdn.example.test/secret-path-token-2/geosite.dat"
  mmdb: "https://private.cdn.example.test/secret-path-token-3/country.mmdb"
  asn: "https://private.cdn.example.test/secret-path-token-4/GeoLite2-ASN.mmdb"
"#,
    )
    .unwrap()
    .unwrap();
    let mut user_recipe = base_recipe.clone();
    user_recipe.verge_merge = Some(user_merge);
    let user_saved = backend
        .execute_profile_with_context(
            AppCommand::ComposeProfile {
                id: None,
                name: "User Merged".into(),
                recipe: Box::new(user_recipe.clone()),
            },
            ui_ctx,
        )
        .unwrap();
    let AppCommandOutput::ComposedProfile(user_composed) = user_saved.output else {
        panic!("expected ComposedProfile");
    };
    assert!(user_composed.yaml.contains("sniffer:"));
    assert!(user_composed.yaml.contains("dns:"));
    assert!(user_composed.yaml.contains("tcp-concurrent: true"));
    assert_eq!(
        backend.profiles.composed_recipe(&user_composed.id).unwrap(),
        user_recipe
    );

    // 2b) Field-aware geox-url.* redaction protects path-only tokens without `?` or `@`
    //     in both verge_get_profile_detail (reading stored source.yaml) and verge_compose_profile output.
    let stored_source = backend.profiles.yaml(&user_composed.id).unwrap();
    for yaml_input in [&stored_source, &user_composed.yaml] {
        let (redacted_user, _, _, _) = crate::config::redact_yaml_str(
            yaml_input,
            &backend.config.secret,
            &[],
            None,
            usize::MAX,
        )
        .unwrap();
        for leaked in [
            "secret-path-token-1",
            "secret-path-token-2",
            "secret-path-token-3",
            "secret-path-token-4",
            "deskpass",
            "home-pass",
        ] {
            assert!(
                !redacted_user.contains(leaked),
                "redacted YAML must not leak '{leaked}': {redacted_user}"
            );
        }
        let parsed_redacted: serde_yaml::Value = serde_yaml::from_str(&redacted_user).unwrap();
        let geox = parsed_redacted.get("geox-url").unwrap();
        for field in ["geoip", "geosite", "mmdb", "asn"] {
            assert_eq!(
                geox.get(field).and_then(serde_yaml::Value::as_str),
                Some("[REDACTED_URL]"),
                "geox-url.{field} must be redacted to [REDACTED_URL]"
            );
        }
    }

    // 3) Agent overwrite of an existing desktop-configured Composed profile MUST reject
    //    omitting or altering desktop-configured protected keys (dns, authentication, tunnels).
    let overwrite_omit_err = backend
        .execute_profile_with_context(
            AppCommand::ComposeProfile {
                id: Some(user_composed.id.clone()),
                name: "User Merged".into(),
                recipe: Box::new(base_recipe.clone()),
            },
            agent_ctx,
        )
        .unwrap_err();
    assert_eq!(overwrite_omit_err.code, ErrorCode::PermissionDenied);
    assert_eq!(
        backend.profiles.composed_recipe(&user_composed.id).unwrap(),
        user_recipe
    );

    // 4) Agent ComposeProfile allows allowlisted keys (e.g. tcp-concurrent, proxy-providers),
    //    and redact_yaml_str redacts custom URLs/headers/auth in compose responses.
    let agent_merge = crate::config::parse_composed_verge_merge_yaml(
        r#"
tcp-concurrent: true
unified-delay: true
proxy-providers:
  corp:
    type: http
    url: "https://provider.example.test/sub/private-provider-token"
    path: "./providers/corp.yaml"
    header:
      Authorization:
        - "Bearer super-secret-token"
"#,
    )
    .unwrap()
    .unwrap();
    let mut agent_recipe = base_recipe;
    agent_recipe.verge_merge = Some(agent_merge);
    let agent_saved = backend
        .execute_profile_with_context(
            AppCommand::ComposeProfile {
                id: None,
                name: "Agent Merged".into(),
                recipe: Box::new(agent_recipe),
            },
            agent_ctx,
        )
        .unwrap();
    let AppCommandOutput::ComposedProfile(agent_composed) = agent_saved.output else {
        panic!("expected ComposedProfile");
    };
    let (redacted, _, _, _) = crate::config::redact_yaml_str(
        &agent_composed.yaml,
        &backend.config.secret,
        &[],
        None,
        usize::MAX,
    )
    .unwrap();
    assert!(redacted.contains("tcp-concurrent: true"));
    assert!(redacted.contains("unified-delay: true"));
    assert!(!redacted.contains("private-provider-token"));
    assert!(!redacted.contains("super-secret-token"));
    assert!(!redacted.contains("home-pass"));
    assert!(redacted.contains("[REDACTED]"));

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_security_and_bug_fix_regressions() {
    let (mut backend, dir) = super::tests::test_backend("mcp-fix");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-fix");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    let base_id = ProfileId::parse("base-sec").unwrap();
    let base_yaml = r#"mode: rule
proxies:
  - name: Secret-SS
    type: ss
    server: 198.51.100.42
    port: 8388
    cipher: aes-128-gcm
    password: ultra-secret-proxy-pass
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Secret-SS, DIRECT]
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile::new(
                base_id.clone(),
                "Base Sec",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            base_yaml,
        )
        .unwrap();
    backend.profiles.select(&base_id).unwrap();
    backend.refresh_sensitive_values();

    // 1. P0: verge_merge_preview redacts JS input so a read-only caller's JS step cannot
    //    exfiltrate proxy secrets into another field (e.g. a rule string).
    let exfil_pipeline = r#"version: 1
steps:
  - id: leak-try
    name: Try Exfil
    enabled: true
    op: js
    with:
      code: |
        function main(config) {
          var pw = (config.proxies && config.proxies[0] && config.proxies[0].password) || "";
          var rev = pw.split("").reverse().join("");
          config.rules = ["DOMAIN," + rev + ".example.com,DIRECT"].concat(config.rules || []);
          return config;
        }
"#;
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergePreview {
            yaml: exfil_pipeline.into(),
            reply: tx,
        },
    );
    let preview = rx.blocking_recv().unwrap().unwrap();
    let rendered = serde_json::to_string(&preview).unwrap();
    let reversed_secret: String = "ultra-secret-proxy-pass".chars().rev().collect();
    assert!(
        !rendered.contains(&reversed_secret) && !rendered.contains("ultra-secret-proxy-pass"),
        "verge_merge_preview must redact JS input so secrets cannot be transformed and leaked: {rendered}"
    );

    // 2. P1: verge_update_network_settings rejects unresolved [REDACTED] placeholders in dns_yaml
    //    even when dns_override is false (both raw and YAML-escaped forms).
    for bad_dns in [
        "enable: true\nnameserver:\n  - https://dns.example.org/[REDACTED]\n",
        "enable: true\nnameserver:\n  - \"https://dns.example.org/\\u005bREDACTED\\u005d\"\n",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::UpdateNetworkSettings {
                auth: auth.clone(),
                input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                    dns_override_enabled: Some(false),
                    dns_yaml: Some(bad_dns.into()),
                    ..Default::default()
                },
                reply: tx,
            },
        );
        let err = rx.blocking_recv().unwrap().unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
    }

    // 3. P1: MergeApply rejects YAML-escaped unresolved placeholder (no longer bypassable via raw contains).
    let escaped_placeholder_merge = "version: 1\nsteps:\n  - id: s1\n    name: S1\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: \"proxies:\\n  - name: P1\\n    type: ss\\n    server: 198.51.100.9\\n    port: 8388\\n    cipher: aes-128-gcm\\n    password: \\\"\\u005bREDACTED\\u005d\\\"\"\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergeApply {
            auth: auth.clone(),
            yaml: escaped_placeholder_merge.into(),
            reply: tx,
        },
    );
    let merge_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(merge_err.code, ErrorCode::ValidationFailed);

    // 4. P2: verge_get_global_layers reports draft step count even when global pipeline is disabled.
    backend
        .profiles
        .set_merge_yaml(
            "version: 1\nsteps:\n  - id: g1\n    name: G1\n    enabled: true\n    op: prepend-rules\n    with:\n      rules: ['DOMAIN,a.example.com,DIRECT']\n",
        )
        .unwrap();
    backend.profiles.set_merge_enabled(false).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let layers = rx.blocking_recv().unwrap().unwrap();
    assert!(!layers.global_merge_enabled);
    assert_eq!(layers.merge_rule_count, 1);

    // 5. P1: CreateLocalProfile undo fingerprint detects subsequent per-profile pipeline edits.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::CreateLocalProfile {
            auth: auth.clone(),
            name: "Undo Guard".into(),
            yaml: base_yaml.into(),
            activate: false,
            reply: tx,
        },
    );
    let created = rx.blocking_recv().unwrap().unwrap();
    let created_id = ProfileId::parse(&created.profile_id).unwrap();
    let snap_id = created.snapshot_id.unwrap();
    backend
        .profiles
        .set_profile_merge_yaml(
            &created_id,
            "version: 1\nsteps:\n  - id: p1\n    name: P1\n    enabled: true\n    op: prepend-rules\n    with:\n      rules: ['DOMAIN,user-edit.example.com,DIRECT']\n",
        )
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: Some(snap_id),
            reply: tx,
        },
    );
    let undo_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(
        undo_err.code,
        ErrorCode::Conflict,
        "reverting CreateLocalProfile must fail with Conflict if user added a profile pipeline"
    );
    assert!(
        backend.profiles.list().iter().any(|p| p.id == created_id),
        "profile with user pipeline edits must not be deleted"
    );

    // 6. P1: UpdateProfile participates in update_scheduler mutual exclusion and rejects stale instance meta.
    let remote_id = ProfileId::parse("remote-mutex").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile::new(
                remote_id.clone(),
                "Remote Mutex",
                ProfileSource::Remote {
                    url: "https://sub.example.test/config.yaml".into(),
                },
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            base_yaml,
        )
        .unwrap();
    let _claimed = backend
        .update_scheduler
        .claim_manual(&backend.profiles, &remote_id)
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfile {
            auth: auth.clone(),
            profile_id: Some(remote_id.as_str().into()),
            reply: tx,
        },
    );
    let conflict = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(conflict.code, ErrorCode::Conflict);
    // Commit with fetch error must still release the scheduler slot.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let expected_meta = backend.profiles.profile_instance_meta(&remote_id);
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: remote_id.clone(),
            profile_name: "Remote Mutex".into(),
            expected_instance_meta: expected_meta,
            result: Err(AppError::new(ErrorCode::PlatformFailed, "network down")),
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().is_err());
    // Slot released: re-claiming succeeds now.
    let _reclaimed = backend
        .update_scheduler
        .claim_manual(&backend.profiles, &remote_id)
        .unwrap();
    // Stale expected_instance_meta rejected cleanly on commit and releases slot.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth,
            profile_id: remote_id.clone(),
            profile_name: "Remote Mutex".into(),
            expected_instance_meta: Some((999_999, 999_999)),
            result: Ok(base_yaml.into()),
            reply: tx,
        },
    );
    let stale_err = rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(stale_err.code, ErrorCode::Conflict);

    // 7. P1: verge_compose_profile(dry_run: true) works in ReadOnly mode over MCP!
    let node_res = backend
        .execute_profile(AppCommand::UpsertManualNode {
            node_id: None,
            display_name: Some("Dry-Node".into()),
            tags: None,
            uri: Some("socks5://u:p@198.51.100.50:1080#Dry-Node".into()),
            yaml: None,
            proxy: None,
            expected_revision: None,
        })
        .unwrap();
    let AppCommandOutput::ManualNodeUpserted(node_out) = node_res.output else {
        panic!("expected ManualNodeUpserted");
    };
    let recipe = crate::domain::ComposedRecipe {
        version: 1,
        nodes: vec![crate::domain::ComposedNode {
            node_id: node_out.node_id.clone(),
            alias: Some("DryExit".into()),
            dialer: None,
        }],
        groups: vec![crate::domain::ComposedGroupSpec {
            name: "Proxy".into(),
            group_type: "select".into(),
            proxies: vec!["DryExit".into()],
            url: None,
            interval: None,
        }],
        routing: crate::domain::ComposedRouting {
            download_proxy: None,
            rules: vec![],
            fallback: "Proxy".into(),
        },
        verge_merge: None,
    };
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadOnly,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let auth_ro = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::ComposeProfile {
            auth: auth_ro.clone(),
            profile_id: None,
            name: "Dry Preview".into(),
            recipe: recipe.clone(),
            dry_run: true,
            reply: tx,
        },
    );
    let dry_out = rx.blocking_recv().unwrap().unwrap();
    assert!(dry_out.dry_run && !dry_out.saved && dry_out.node_count == 1);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::ComposeProfile {
            auth: auth_ro,
            profile_id: None,
            name: "Blocked Save".into(),
            recipe: recipe.clone(),
            dry_run: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // Switch back to ReadWrite for remaining assertions.
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 8. P2: verge_update_profile_yaml on composed profile returns impact_warning.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::ComposeProfile {
            auth: auth.clone(),
            profile_id: None,
            name: "Composed Target".into(),
            recipe,
            dry_run: false,
            reply: tx,
        },
    );
    let composed_out = rx.blocking_recv().unwrap().unwrap();
    let composed_id = composed_out.profile_id.unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateProfileYaml {
            auth: auth.clone(),
            profile_id: composed_id,
            yaml: base_yaml.into(),
            allow_remote_overwrite: false,
            reply: tx,
        },
    );
    let edited = rx.blocking_recv().unwrap().unwrap();
    assert!(edited.applied);
    assert!(
        edited
            .impact_warning
            .as_deref()
            .is_some_and(|w| w.contains("composed.yaml")),
        "expected composed overwrite warning, got: {:?}",
        edited.impact_warning
    );

    // 9. P2: tap_update_rules rejects [REDACTED] placeholder values.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::TapUpdateRules {
            auth: auth.clone(),
            input: crate::mcp::backend::McpTapUpdateRulesInput {
                groups: vec![],
                values: Some(std::collections::BTreeMap::from([(
                    "api_key".into(),
                    "[REDACTED]".into(),
                )])),
                breakpoints: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // 10. P1: verge_delay_test rejects loopback/private/credentialed URLs.
    for bad_url in [
        "http://127.0.0.1:8080/health",
        "http://169.254.169.254/latest/meta-data/",
        "http://user:pass@example.com/probe",
        "http://localhost:31415/mcp",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::DelayTest {
                proxy: "Secret-SS".into(),
                url: Some(bad_url.into()),
                timeout_ms: Some(1000),
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::InvalidInput,
            "expected delay test to reject URL {bad_url}"
        );
    }

    // 11. P0: verge_merge_preview with enabled JS + private dns/geox-url preserves top-level
    //     redaction context (no private DoH/GeoX path leak) and produces zero spurious diffs on no-op JS.
    let dns_geox_id = ProfileId::parse("dns-geox-sec").unwrap();
    let dns_geox_yaml = r#"mode: rule
dns:
  enable: true
  nameserver:
    - https://dns.private.example/secret-doh-path-999
geox-url:
  geoip: https://mirror.example.test/private-geox-token/geoip.dat
proxies:
  - name: Secret-SS
    type: ss
    server: 198.51.100.42
    port: 8388
    cipher: aes-128-gcm
    password: ultra-secret-proxy-pass
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Secret-SS, DIRECT]
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile::new(
                dns_geox_id.clone(),
                "DNS GeoX Sec",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            dns_geox_yaml,
        )
        .unwrap();
    backend.profiles.select(&dns_geox_id).unwrap();
    let noop_js_pipeline = r#"version: 1
steps:
  - id: noop-js
    name: Noop JS
    enabled: true
    op: js
    with:
      code: |
        function main(config) { return config; }
"#;
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergePreview {
            yaml: noop_js_pipeline.into(),
            reply: tx,
        },
    );
    let noop_preview = rx.blocking_recv().unwrap().unwrap();
    let noop_json = serde_json::to_string(&noop_preview).unwrap();
    assert!(
        !noop_json.contains("secret-doh-path-999") && !noop_json.contains("private-geox-token"),
        "JS preview must never leak private DNS/GeoX URL paths: {noop_json}"
    );
    assert!(
        noop_preview.changed_keys.is_empty(),
        "no-op JS preview must not emit spurious diffs for redacted fields: {:?}",
        noop_preview.changed_keys
    );

    // 12. P1: double-encoded inner YAML placeholder in raw-yaml.with.yaml is rejected by MergeApply.
    let inner_escaped_merge = "version: 1\nsteps:\n  - id: s-inner\n    name: Inner\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        proxies:\n          - name: P2\n            type: ss\n            server: 198.51.100.11\n            port: 8388\n            cipher: aes-128-gcm\n            password: \"\\u005bREDACTED\\u005d\"\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::MergeApply {
            auth: auth.clone(),
            yaml: inner_escaped_merge.into(),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // 13. P2: tagged YAML-escaped placeholder in dns_yaml is rejected.
    let tagged_dns = "enable: true\nnameserver:\n  - !custom \"https://dns.example.org/\\u005bREDACTED\\u005d\"\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkSettingsInput {
                dns_override_enabled: Some(false),
                dns_yaml: Some(tagged_dns.into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::ValidationFailed
    );

    // 14. P1: verge_add_rule(dry_run: true) with an enabled script writes zero `.preview` files.
    backend
        .profiles
        .set_script(
            Some(&dns_geox_id),
            &crate::script::ProfileScript {
                draft: "function main(c){return c;}".into(),
                active: Some("function main(c){return c;}".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let compiled_dir = backend.config.paths().compiled_profile_dir(dns_geox_id.as_str());
    let _ = fs::remove_dir_all(&compiled_dir);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::AddRule {
            auth: auth.clone(),
            rule: "DOMAIN,dry-cache-check.example.com,DIRECT".into(),
            dry_run: true,
            reply: tx,
        },
    );
    let add_dry = rx.blocking_recv().unwrap().unwrap();
    assert!(add_dry.dry_run);
    let has_preview_files = fs::read_dir(&compiled_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().contains(".preview"));
    assert!(
        !has_preview_files,
        "verge_add_rule(dry_run: true) must not write .preview compile cache files"
    );

    // 15. P0: DaemonMcpTask::UpdateGeoData(confirmed: true) resolves `runtime/mihomo` (not legacy `data_dir/mihomo`).
    //     Placing a non-regular entry `runtime/mihomo/geoip.dat` makes `geo_asset` return `ValidationFailed`
    //     deterministically offline (whereas legacy `data_dir/mihomo` would fail with `StorageFailed`/`ENOENT`).
    assert!(!dir.join("mihomo").exists());
    let mihomo_work = backend.config.paths().mihomo_work_dir();
    fs::create_dir_all(mihomo_work.join("geoip.dat")).unwrap();
    let mihomo_cfg = crate::mihomo::MihomoConfig {
        binary: backend.config.binary.clone(),
        working_dir: mihomo_work,
        controller: backend.config.controller,
        secret: backend.config.secret.clone(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(50),
        stop_timeout: Duration::from_secs(1),
        log_capacity: 64,
    };
    let runtime_yaml = backend.config.paths().runtime_config_yaml();
    fs::write(&runtime_yaml, "mode: rule\n").unwrap();
    let supervisor = crate::mihomo::CoreSupervisor::new(mihomo_cfg, runtime_yaml).unwrap();
    let transport = crate::mihomo::TcpControllerTransport::new(
        backend.config.controller,
        backend.config.secret.clone(),
        Duration::from_millis(200),
    )
    .unwrap();
    let runtime = crate::application::MihomoRuntime::new(
        crate::mihomo::MihomoClient::new(transport),
        backend.config.controller,
        backend.config.secret.clone(),
        crate::mihomo::RealtimeOptions::default(),
    )
    .unwrap();
    backend.engine = Some(Engine {
        supervisor,
        runtime,
    });
    let (geo_tx2, geo_rx2) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateGeoData {
            auth,
            kind: "geoip".into(),
            confirmed: true,
            reply: geo_tx2,
        },
    );
    let geo_err = geo_rx2.blocking_recv().unwrap().unwrap_err();
    assert_eq!(
        geo_err.code,
        ErrorCode::ValidationFailed,
        "UpdateGeoData must inspect runtime/mihomo (got {geo_err:?})"
    );
    assert!(
        geo_err.message.contains("regular file"),
        "expected geo_asset regular-file error from runtime/mihomo, got: {}",
        geo_err.message
    );
    assert!(!backend.geo_job_running);
    assert!(!dir.join("updates").exists());

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_pipeline_toggle_warnings_and_three_state_script_flow() {
    let (mut backend, dir) = super::tests::test_backend("mcp-b1-b7");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-b1-b7");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();
    let effective_yaml_str = |backend: &Backend, id: &ProfileId| {
        serde_yaml::to_string(&backend.profiles.effective_value(id).unwrap()).unwrap()
    };

    let pid = ProfileId::parse("p-b1b7").unwrap();
    let base_yaml = r#"mode: rule
proxies:
  - name: NodeA
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: base-secret-pass
proxy-groups:
  - name: Proxy
    type: select
    proxies: [NodeA, DIRECT]
rules:
  - MATCH,Proxy
"#;
    backend
        .profiles
        .import(
            crate::domain::Profile::new(
                pid.clone(),
                "B1B7 Profile",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            base_yaml,
        )
        .unwrap();
    backend.profiles.select(&pid).unwrap();

    // 1. Add a profile pipeline step referencing a missing node + a prepend-rules step.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            step: serde_json::json!({
                "id": "missing-node-step",
                "name": "Missing Pool Node",
                "enabled": true,
                "on-missing": "warn",
                "op": "proxy-node",
                "with": { "target": { "node-id": "deadbeef" } }
            }),
            position: None,
            expected_revision: None,
            reply: tx,
        },
    );
    let mut_out = rx.blocking_recv().unwrap().unwrap();
    assert!(mut_out.enabled);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineUpsertStep {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            step: serde_json::json!({
                "id": "rule-step",
                "name": "Add Example Rule",
                "enabled": true,
                "op": "prepend-rules",
                "with": { "rules": ["DOMAIN,toggle-check.example.com,DIRECT"] }
            }),
            position: None,
            expected_revision: Some(mut_out.revision),
            reply: tx,
        },
    );
    let mut_out2 = rx.blocking_recv().unwrap().unwrap();

    // 2. verge_pipeline_get exposes redacted warnings (missing node ID).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineGet {
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            reply: tx,
        },
    );
    let got = rx.blocking_recv().unwrap().unwrap();
    assert!(
        got.warnings
            .iter()
            .any(|w| w.step_id == "missing-node-step" && w.message.contains("deadbeef")),
        "expected missing-node warning in verge_pipeline_get, got {:?}",
        got.warnings
    );

    // 3. verge_pipeline_set_enabled: stale CAS fails with Conflict.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: false,
            expected_revision: Some("stale_rev".into()),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    // 4. Disable profile pipeline via verge_pipeline_set_enabled and verify effective YAML + undo.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: false,
            expected_revision: Some(mut_out2.revision),
            reply: tx,
        },
    );
    let toggled_off = rx.blocking_recv().unwrap().unwrap();
    assert!(!toggled_off.enabled);
    assert_eq!(toggled_off.action, "disabled");
    assert!(toggled_off.undo_snapshot_id.is_some());
    let eff_off = effective_yaml_str(&backend, &pid);
    assert!(!eff_off.contains("toggle-check.example.com"));

    // Undo restores enabled=true.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: toggled_off.undo_snapshot_id,
            reply: tx,
        },
    );
    let reverted = rx.blocking_recv().unwrap().unwrap();
    assert!(reverted.reverted);
    assert!(backend.profiles.profile_merge_enabled(&pid));
    let eff_on = effective_yaml_str(&backend, &pid);
    assert!(eff_on.contains("toggle-check.example.com"));

    // 5. Desktop-authored global pipeline mutating protected `dns:` cannot be disabled by MCP.
    backend
        .profiles
        .set_merge_yaml(
            "version: 1\nsteps:\n  - id: desktop-dns\n    name: Desktop DNS\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        dns:\n          enable: true\n          nameserver:\n            - 1.1.1.1\n",
        )
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "global".into(),
            profile_id: None,
            enabled: false,
            expected_revision: None,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Clean up global pipeline for subsequent script tests.
    backend.profiles.set_merge_yaml("version: 1\nsteps: []\n").unwrap();

    // 6. Enabling a pipeline that contains a disabled invalid JS step succeeds (does not run disabled step).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "global".into(),
            profile_id: None,
            enabled: false,
            expected_revision: None,
            reply: tx,
        },
    );
    assert!(!rx.blocking_recv().unwrap().unwrap().enabled);
    backend
        .profiles
        .set_merge_yaml(
            "version: 1\nsteps:\n  - id: disabled-bad-js\n    name: Disabled Broken JS\n    enabled: false\n    op: js\n    with:\n      code: \"function main(c){ throw new Error('boom'); }\"\n",
        )
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "global".into(),
            profile_id: None,
            enabled: true,
            expected_revision: None,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().enabled);
    backend.profiles.set_merge_yaml("version: 1\nsteps: []\n").unwrap();

    // 7. 3-state script flow: save_draft -> detail metadata -> publish_draft (CAS + orthogonal enabled) -> set_script_enabled -> undo.
    let draft_src = "function main(config) {\n  config.rules = ['DOMAIN,script-v2.example.com,DIRECT'].concat(config.rules || []);\n  return config;\n}\n";
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SaveScriptDraft {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            script: draft_src.into(),
            reply: tx,
        },
    );
    let saved = rx.blocking_recv().unwrap().unwrap();
    assert!(!saved.enabled);
    assert!(saved.has_draft);
    assert!(!saved.reloaded);
    assert!(!saved.revision.is_empty());

    // Profile detail reflects 3-state fields.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetProfileDetail {
            profile_id: Some(pid.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    let detail = rx.blocking_recv().unwrap().unwrap();
    assert!(!detail.script_enabled);
    assert!(!detail.script_has_published);
    assert!(detail.script_has_draft);
    assert_eq!(detail.script_revision, saved.revision);

    // Enabling before publishing is rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetScriptEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Publishing with wrong revision returns Conflict.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PublishScriptDraft {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            script: None,
            expected_revision: "wrong_rev".into(),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    // Publishing inline script that mutates protected `dns` is rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PublishScriptDraft {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            script: Some("function main(c){ c.dns = { enable: true, nameserver: ['8.8.8.8'] }; return c; }".into()),
            expected_revision: saved.revision.clone(),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // Publish valid draft with matching CAS revision: preserves orthogonal enabled=false!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PublishScriptDraft {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            script: None,
            expected_revision: saved.revision,
            reply: tx,
        },
    );
    let published = rx.blocking_recv().unwrap().unwrap();
    assert!(!published.enabled, "publishing draft must not silently enable script");
    assert!(!published.has_draft);
    assert!(!published.reloaded);
    assert!(!effective_yaml_str(&backend, &pid).contains("script-v2.example.com"));

    // Now enable via verge_set_script_enabled -> effective YAML applies the published script.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetScriptEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: true,
            reply: tx,
        },
    );
    let enabled_out = rx.blocking_recv().unwrap().unwrap();
    assert!(enabled_out.enabled);
    assert!(effective_yaml_str(&backend, &pid).contains("script-v2.example.com"));

    // Disable via verge_set_script_enabled -> keeps published script intact, undo re-enables.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SetScriptEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: false,
            reply: tx,
        },
    );
    let disabled_out = rx.blocking_recv().unwrap().unwrap();
    assert!(!disabled_out.enabled);
    assert!(!effective_yaml_str(&backend, &pid).contains("script-v2.example.com"));

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetProfileDetail {
            profile_id: Some(pid.as_str().into()),
            name: None,
            section: None,
            max_chars: None,
            reply: tx,
        },
    );
    let detail_after_disable = rx.blocking_recv().unwrap().unwrap();
    assert!(!detail_after_disable.script_enabled);
    assert!(detail_after_disable.script_has_published);
    assert!(!detail_after_disable.script_has_draft);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: disabled_out.snapshot_id,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().reverted);
    assert!(effective_yaml_str(&backend, &pid).contains("script-v2.example.com"));

    // Global layers also exposes 3-state global script fields.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SaveScriptDraft {
            auth: auth.clone(),
            scope: "global".into(),
            profile_id: None,
            script: "function main(c){ return c; }\n".into(),
            reply: tx,
        },
    );
    let g_saved = rx.blocking_recv().unwrap().unwrap();
    assert!(g_saved.has_draft);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetGlobalLayers(tx),
    );
    let gl = rx.blocking_recv().unwrap().unwrap();
    assert!(!gl.global_script_enabled);
    assert!(!gl.global_script_has_published);
    assert!(gl.global_script_has_draft);
    assert_eq!(gl.global_script_revision, g_saved.revision);

    // 8. Scope-isolated pipeline warnings: global pipeline_get must NOT include profile pipeline warnings,
    //    and a broken global pipeline surfaces a redacted compile-failure warning instead of [].
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineGet {
            scope: "global".into(),
            profile_id: None,
            reply: tx,
        },
    );
    let global_got = rx.blocking_recv().unwrap().unwrap();
    assert!(
        !global_got
            .warnings
            .iter()
            .any(|w| w.step_id == "missing-node-step"),
        "global verge_pipeline_get must not leak profile warnings: {:?}",
        global_got.warnings
    );

    // 9. Toggling pipeline enabled uses MergeChange::Enabled without overwriting pipeline.yaml on disk.
    let profile_pipeline_path = backend.profiles.paths().profile_pipeline_file(pid.as_str());
    let comment_marker = "# external-user-comment-preserved\n";
    let existing_disk = fs::read_to_string(&profile_pipeline_path).unwrap();
    fs::write(&profile_pipeline_path, format!("{comment_marker}{existing_disk}")).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: auth.clone(),
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            enabled: false,
            expected_revision: None,
            reply: tx,
        },
    );
    assert!(!rx.blocking_recv().unwrap().unwrap().enabled);
    let after_toggle_disk = fs::read_to_string(&profile_pipeline_path).unwrap();
    assert!(
        after_toggle_disk.starts_with(comment_marker),
        "verge_pipeline_set_enabled must not clobber disk pipeline.yaml"
    );

    // 10. Saving a script draft is blocked if any pipeline js.file step references that draft file.
    backend
        .profiles
        .set_profile_merge_yaml(
            &pid,
            "version: 1\nsteps:\n  - id: draft-ref-js\n    name: Draft Ref JS\n    enabled: true\n    op: js\n    with:\n      file: script.draft.js\n",
        )
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::SaveScriptDraft {
            auth,
            scope: "profile".into(),
            profile_id: Some(pid.as_str().into()),
            script: "function main(c){ c.dns = { enable: true }; return c; }".into(),
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // 11. Zero-profile global pipeline toggle still blocks desktop raw-yaml `dns:` mutation.
    let (mut empty_backend, empty_dir) = super::tests::test_backend("mcp-b1-empty");
    empty_backend.config.binary = super::tests::test_validator_binary(&empty_dir, true);
    let empty_sock = unique_sock("mcp-b1-empty");
    let (empty_server, _empty_incoming) = IpcServer::bind(&empty_sock).unwrap();
    let mut empty_tray = tray::TrayState::new();
    let (empty_ev_tx, _empty_ev_rx) = mpsc::channel();
    empty_backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            empty_ev_tx.clone(),
        )));
    let empty_port = pick_free_port();
    empty_backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port: empty_port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let empty_tok = empty_backend.mcp.snapshot().static_token.unwrap();
    let empty_auth = empty_backend
        .mcp
        .shared_state()
        .authenticate_bearer(&empty_tok)
        .unwrap();
    empty_backend
        .profiles
        .set_merge_yaml(
            "version: 1\nsteps:\n  - id: desktop-dns-0\n    name: Desktop DNS 0\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        dns:\n          enable: true\n          nameserver:\n            - 1.1.1.1\n",
        )
        .unwrap();
    empty_backend.execute_mcp_merge_enabled(false).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut empty_backend,
        &empty_server,
        &mut empty_tray,
        &empty_ev_tx,
        super::mcp::DaemonMcpTask::PipelineSetEnabled {
            auth: empty_auth,
            scope: "global".into(),
            profile_id: None,
            enabled: true,
            expected_revision: None,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    empty_backend.shutdown();
    let _ = fs::remove_dir_all(&empty_dir);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_composed_get_regenerate_redaction_and_node_delete_composed_hints() {
    let (mut backend, dir) = super::tests::test_backend("mcp-b3");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-b3");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. Add two manual nodes to the Node Pool via MCP NodeUpsert.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("Home-Exit".into()),
                uri: Some(
                    "ss://YWVzLTEyOC1nY206c3VwZXItc2VjcmV0LXBhc3M=@198.51.100.10:8388#Home-Exit"
                        .into(),
                ),
                proxy: None,
                yaml: None,
                tags: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let n1_id = rx.blocking_recv().unwrap().unwrap().node_id;

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("Backup-Exit".into()),
                uri: Some(
                    "ss://YWVzLTEyOC1nY206YmFja3VwLXNlY3JldA==@198.51.100.11:8388#Backup-Exit"
                        .into(),
                ),
                proxy: None,
                yaml: None,
                tags: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let n2_id = rx.blocking_recv().unwrap().unwrap().node_id;

    // 2. Create a desktop-authored composed profile whose `verge-merge` has sensitive credentials
    //    (private DoH URL, geox-url token, proxy-provider token) and a group healthcheck URL with token.
    let mut verge_merge = serde_json::Map::new();
    verge_merge.insert("tcp-concurrent".into(), serde_json::json!(true));
    verge_merge.insert(
        "dns".into(),
        serde_json::json!({
            "enable": true,
            "nameserver": ["https://dns.private.example/secret-doh-path-b3"]
        }),
    );
    verge_merge.insert(
        "geox-url".into(),
        serde_json::json!({
            "geoip": "https://mirror.example.test/secret-geox-b3/geoip.dat"
        }),
    );
    verge_merge.insert(
        "proxy-providers".into(),
        serde_json::json!({
            "corp": {
                "type": "http",
                "url": "https://sub.example.test/feed?token=secret-prov-b3",
                "header": { "Authorization": ["Bearer secret-bearer-b3"] }
            }
        }),
    );
    verge_merge.insert(
        "tls".into(),
        serde_json::json!({
            "certificate": "PUBLIC_CERT_DATA",
            "key": "-----BEGIN PRIVATE KEY-----\nSECRET_TLS_KEY_MATERIAL_B3\n-----END PRIVATE KEY-----"
        }),
    );
    // Also import a Local profile whose pool node is referenced in the composed recipe
    // (must NOT be misreported in missing_node_ids!).
    let sub_pid = ProfileId::parse("sub-pool-b3").unwrap();
    backend
        .profiles
        .import(
            crate::domain::Profile::new(
                sub_pid,
                "Sub Pool B3",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                100,
                None,
            )
            .unwrap(),
            "mode: rule\nproxies:\n  - name: SubNode-B3\n    type: ss\n    server: 198.51.100.22\n    port: 8388\n    cipher: aes-128-gcm\n    password: sub-pool-secret-b3\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [SubNode-B3, DIRECT]\nrules:\n  - MATCH,Proxy\n",
        )
        .unwrap();
    let sub_pool_node_id = backend
        .profiles
        .pool_proxies()
        .unwrap()
        .into_iter()
        .find(|(_, map)| {
            map.get(serde_yaml::Value::String("name".into()))
                .and_then(serde_yaml::Value::as_str)
                == Some("SubNode-B3")
        })
        .map(|(id, _)| id)
        .expect("expected SubNode-B3 in unified node pool");
    let recipe = crate::domain::ComposedRecipe {
        version: 1,
        nodes: vec![
            crate::domain::ComposedNode {
                node_id: n1_id,
                alias: Some("Home".into()),
                dialer: None,
            },
            crate::domain::ComposedNode {
                // Intentional surrounding whitespace to test trim-aware matching in delete hints & get_composition
                node_id: format!("  {n2_id}  "),
                alias: Some("Backup".into()),
                dialer: None,
            },
            crate::domain::ComposedNode {
                node_id: sub_pool_node_id,
                alias: Some("SubNode".into()),
                dialer: None,
            },
        ],
        groups: vec![crate::domain::ComposedGroupSpec {
            name: "Proxy".into(),
            group_type: "url-test".into(),
            proxies: vec!["Home".into(), "Backup".into(), "SubNode".into()],
            url: Some("https://check.example.test/ping?secret=group-tok-b3".into()),
            interval: Some(300),
        }],
        routing: crate::domain::ComposedRouting {
            rules: Vec::new(),
            fallback: "Proxy".into(),
            download_proxy: None,
        },
        verge_merge: Some(verge_merge),
    };
    let created = backend
        .execute_profile(AppCommand::ComposeProfile {
            id: Some(ProfileId::parse("comp-b3").unwrap()),
            name: "Composed B3".into(),
            recipe: Box::new(recipe),
        })
        .unwrap();
    let AppCommandOutput::ComposedProfile(created) = created.output else {
        panic!("expected ComposedProfile output");
    };
    let comp_id = created.id.as_str().to_owned();
    backend.refresh_sensitive_values();

    // 3. verge_get_composition returns redacted recipe (zero secret leakage), has_previous_snapshot=false, missing_node_ids=[].
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetComposition {
            profile_id: Some(comp_id.clone()),
            name: None,
            reply: tx,
        },
    );
    let got = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(got.profile_id, comp_id);
    assert!(!got.has_previous_snapshot);
    assert!(got.missing_node_ids.is_empty());
    let got_json = serde_json::to_string(&got).unwrap();
    for secret in [
        "secret-doh-path-b3",
        "secret-geox-b3",
        "secret-prov-b3",
        "secret-bearer-b3",
        "group-tok-b3",
        "super-secret-pass",
        "SECRET_TLS_KEY_MATERIAL_B3",
    ] {
        assert!(
            !got_json.contains(secret),
            "verge_get_composition leaked secret '{secret}': {got_json}"
        );
    }

    // 4. verge_node_delete(confirmed: false) surfaces `affected_composed_profiles` hint without blocking deletion.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: n2_id.clone(),
            expected_revision: None,
            confirmed: false,
            reply: tx,
        },
    );
    let del_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(del_preview.needs_confirmation);
    assert!(!del_preview.blocked_by_references);
    assert_eq!(
        del_preview.affected_composed_profiles,
        vec![format!("Composed B3 ({comp_id})")]
    );
    assert!(
        del_preview
            .impact_warning
            .as_deref()
            .is_some_and(|w| w.contains(&comp_id))
    );

    // Delete n2 with confirmed=true -> verge_get_composition now reports n2 in missing_node_ids.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelete {
            auth: auth.clone(),
            node_id: n2_id.clone(),
            expected_revision: None,
            confirmed: true,
            reply: tx,
        },
    );
    let del_done = rx.blocking_recv().unwrap().unwrap();
    assert!(del_done.deleted);
    assert_eq!(
        del_done.affected_composed_profiles,
        vec![format!("Composed B3 ({comp_id})")]
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetComposition {
            profile_id: Some(comp_id.clone()),
            name: None,
            reply: tx,
        },
    );
    let got_missing = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(got_missing.missing_node_ids, vec![n2_id.clone()]);

    // 5. verge_regenerate_composed_profile(dry_run: true) previews regenerated redacted YAML without rotating previous.yaml.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth: auth.clone(),
            profile_id: comp_id.clone(),
            dry_run: true,
            reply: tx,
        },
    );
    let regen_dry = rx.blocking_recv().unwrap().unwrap();
    assert!(regen_dry.dry_run);
    assert!(!regen_dry.saved);
    assert_eq!(regen_dry.node_count, 2);
    assert_eq!(regen_dry.missing_node_ids, vec![n2_id]);
    assert!(!regen_dry.yaml.contains("super-secret-pass"));
    assert!(!regen_dry.yaml.contains("SECRET_TLS_KEY_MATERIAL_B3"));
    assert!(
        !backend
            .profiles
            .paths()
            .profile_previous_file(&comp_id)
            .exists()
    );

    // 6. With n2 still missing, MCP regenerate(dry_run: false) refuses unresolved warnings with Conflict.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth: auth.clone(),
            profile_id: comp_id.clone(),
            dry_run: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    // Restore n2 via UndoRing, then regenerate(dry_run: false) succeeds & rotates previous.yaml.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: del_done.undo_snapshot_id,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().reverted);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth: auth.clone(),
            profile_id: comp_id.clone(),
            dry_run: false,
            reply: tx,
        },
    );
    let regen_saved = rx.blocking_recv().unwrap().unwrap();
    assert!(!regen_saved.dry_run);
    assert!(regen_saved.saved);
    assert_eq!(regen_saved.node_count, 3);
    assert!(
        backend
            .profiles
            .paths()
            .profile_previous_file(&comp_id)
            .is_file()
    );

    // 7a. If desktop removed a protected key (`dns:`) from source.yaml while composed.yaml still has it,
    //     MCP regenerate must NOT re-introduce it (PermissionDenied).
    let comp_pid = ProfileId::parse(&comp_id).unwrap();
    let cur_source = backend.profiles.yaml(&comp_pid).unwrap();
    let mut parsed_src: serde_yaml::Mapping = serde_yaml::from_str(&cur_source).unwrap();
    parsed_src.remove(serde_yaml::Value::String("dns".into()));
    let without_dns = serde_yaml::to_string(&parsed_src).unwrap();
    let source_path = backend.profiles.paths().profile_dir(&comp_id).join("source.yaml");
    fs::write(&source_path, &without_dns).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth: auth.clone(),
            profile_id: comp_id.clone(),
            dry_run: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Restore original source.yaml before testing added protected key & active rule_job path.
    fs::write(&source_path, &cur_source).unwrap();

    // 7b. If desktop edited source.yaml to add a protected key (`external-controller`) not in composed.yaml,
    //     MCP regeneration is blocked with PermissionDenied (including when active with Engine attached,
    //     exercising rule_job::prepare).
    backend.profiles.select(&comp_pid).unwrap();
    let mihomo_work = backend.config.paths().mihomo_work_dir();
    fs::create_dir_all(&mihomo_work).unwrap();
    let runtime_yaml = backend.config.paths().runtime_config_yaml();
    fs::write(&runtime_yaml, "mode: rule\n").unwrap();
    let supervisor = crate::mihomo::CoreSupervisor::new(
        crate::mihomo::MihomoConfig {
            binary: backend.config.binary.clone(),
            working_dir: mihomo_work,
            controller: backend.config.controller,
            secret: backend.config.secret.clone(),
            max_restarts: 1,
            restart_backoff: Duration::from_millis(50),
            stop_timeout: Duration::from_secs(1),
            log_capacity: 64,
        },
        runtime_yaml,
    )
    .unwrap();
    let transport = crate::mihomo::TcpControllerTransport::new(
        backend.config.controller,
        backend.config.secret.clone(),
        Duration::from_millis(200),
    )
    .unwrap();
    let runtime = crate::application::MihomoRuntime::new(
        crate::mihomo::MihomoClient::new(transport),
        backend.config.controller,
        backend.config.secret.clone(),
        crate::mihomo::RealtimeOptions::default(),
    )
    .unwrap();
    backend.engine = Some(Engine {
        supervisor,
        runtime,
    });
    fs::write(
        &source_path,
        format!("external-controller: 127.0.0.1:9099\n{cur_source}"),
    )
    .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth: auth.clone(),
            profile_id: comp_id.clone(),
            dry_run: false,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Also exercise rule_job::start directly on active composed profile with agent actor.
    let mut command_buses = std::collections::HashMap::new();
    let mut isolated_jobs = 0usize;
    let (job_tx, job_rx) = tokio::sync::oneshot::channel();
    super::rule_job::start(
        &mut backend,
        &event_tx,
        &AppCommand::RegenerateComposedProfile {
            id: comp_pid.clone(),
        },
        crate::domain::CommandContext {
            actor: crate::domain::CommandActor::Agent,
            approval: None,
        },
        super::rule_job::Origin::Mcp {
            auth: auth.clone(),
            reply: Box::new(move |_backend, _server, _tray, res| {
                let _ = job_tx.send(res);
            }),
        },
    );
    // `prepare` fails synchronously with PermissionDenied and sends RulesChecked immediately.
    let ev = _event_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("expected RulesChecked event");
    let DaemonEvent::RulesChecked(result) = ev else {
        panic!("expected RulesChecked");
    };
    super::rule_job::finish(
        &mut backend,
        &server,
        &mut command_buses,
        &mut tray_state,
        &event_tx,
        &mut isolated_jobs,
        result,
    );
    let job_err = job_rx.blocking_recv().unwrap().unwrap_err();
    assert_eq!(job_err.code, ErrorCode::PermissionDenied);

    // 7c. Active composed regenerate via handle_task goes through async rule_job and rolls back
    //     disk state cleanly when live core reload fails.
    fs::write(&source_path, &cur_source).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RegenerateComposedProfile {
            auth,
            profile_id: comp_id,
            dry_run: false,
            reply: tx,
        },
    );
    let ev2 = _event_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("expected RulesChecked event for active composed regenerate");
    let DaemonEvent::RulesChecked(result2) = ev2 else {
        panic!("expected RulesChecked for active composed regenerate");
    };
    super::rule_job::finish(
        &mut backend,
        &server,
        &mut command_buses,
        &mut tray_state,
        &event_tx,
        &mut isolated_jobs,
        result2,
    );
    // Mock engine controller is not listening, so live reload fails and transactional rollback preserves source.yaml.
    assert!(rx.blocking_recv().unwrap().is_err());
    assert_eq!(backend.profiles.yaml(&comp_pid).unwrap(), cur_source);

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_rulesets_crud_security_references_and_undo() {
    let (mut backend, dir) = super::tests::test_backend("mcp-b2");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-b2");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // 1. Seed a mixed-case desktop file-backed ruleset (`DesktopFileRs`) and a desktop credentialed http ruleset.
    let local_file = dir.join("desktop-rules.yaml");
    fs::write(&local_file, "payload:\n  - '+.corp.example.com'\n").unwrap();
    let paths = backend.profiles.paths();
    crate::config::rulesets::upsert(
        &paths,
        crate::domain::RuleSet {
            id: "DesktopFileRs".into(),
            name: "Desktop File RS".into(),
            category: "custom".into(),
            source: "file".into(),
            behavior: "domain".into(),
            format: "yaml".into(),
            url: None,
            path: Some(local_file.to_string_lossy().into_owned()),
            payload: Vec::new(),
            interval: None,
            builtin: false,
        },
    )
    .unwrap();
    crate::config::rulesets::upsert(
        &paths,
        crate::domain::RuleSet {
            id: "desktop_secret_http".into(),
            name: "Desktop Secret HTTP".into(),
            category: "custom".into(),
            source: "http".into(),
            behavior: "domain".into(),
            format: "yaml".into(),
            url: Some("https://rules.example.com/list.yaml?token=super-secret-rs-tok".into()),
            path: None,
            payload: Vec::new(),
            interval: Some(86400),
            builtin: false,
        },
    )
    .unwrap();

    // 2. verge_rulesets_list exposes built-ins + templates, redacts query URLs, and hides file paths.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetsList(tx),
    );
    let listed = rx.blocking_recv().unwrap().unwrap();
    assert!(listed.rulesets.iter().any(|r| r.id == "private" && r.builtin));
    assert_eq!(listed.templates.len(), 4);
    let file_item = listed
        .rulesets
        .iter()
        .find(|r| r.id == "DesktopFileRs")
        .unwrap();
    assert!(file_item.has_managed_file);
    let file_item_json = serde_json::to_string(file_item).unwrap();
    assert!(
        !file_item_json.contains("rulesets/") && !file_item_json.contains(".yaml"),
        "managed file path must not be exposed on file-backed ruleset: {file_item_json}"
    );
    let http_item = listed
        .rulesets
        .iter()
        .find(|r| r.id == "desktop_secret_http")
        .unwrap();
    assert_eq!(http_item.url.as_deref(), Some("[REDACTED_URL]"));
    let listed_json = serde_json::to_string(&listed).unwrap();
    assert!(!listed_json.contains("super-secret-rs-tok"));
    assert!(!listed_json.contains("desktop-rules.yaml"));

    // 3. Security guards on verge_ruleset_upsert: reject file source, desktop file overwrite, builtin overwrite, private/credentialed URLs.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpRuleSetUpsertInput {
                id: "evil_file".into(),
                name: "Evil File".into(),
                category: None,
                source: "file".into(),
                behavior: "domain".into(),
                format: "yaml".into(),
                url: None,
                payload: None,
                interval: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpRuleSetUpsertInput {
                id: "DesktopFileRs".into(),
                name: "Clobber".into(),
                category: None,
                source: "inline".into(),
                behavior: "domain".into(),
                format: "yaml".into(),
                url: None,
                payload: Some(vec!["+.example.com".into()]),
                interval: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Verify the mixed-case desktop file ruleset was NOT overwritten on disk.
    assert_eq!(
        crate::config::rulesets::load(&paths)
            .unwrap()
            .iter()
            .find(|r| r.id == "DesktopFileRs")
            .unwrap()
            .source,
        "file"
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpRuleSetUpsertInput {
                id: "private".into(),
                name: "Clobber Builtin".into(),
                category: None,
                source: "inline".into(),
                behavior: "domain".into(),
                format: "yaml".into(),
                url: None,
                payload: Some(vec!["+.example.com".into()]),
                interval: None,
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    for bad_url in [
        "http://127.0.0.1:8080/rules.yaml",
        "http://192.168.1.1/rules.yaml",
        "https://user:pass@rules.example.com/list.yaml",
        "[REDACTED_URL]",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::RuleSetUpsert {
                auth: auth.clone(),
                input: crate::mcp::backend::McpRuleSetUpsertInput {
                    id: "bad_http_rs".into(),
                    name: "Bad HTTP".into(),
                    category: None,
                    source: "http".into(),
                    behavior: "domain".into(),
                    format: "yaml".into(),
                    url: Some(bad_url.into()),
                    payload: None,
                    interval: Some(3600),
                },
                reply: tx,
            },
        );
        assert!(
            rx.blocking_recv().unwrap().is_err(),
            "expected ruleset upsert to reject URL {bad_url}"
        );
    }

    // 4. Create inline ruleset + public HTTP ruleset via MCP; reference inline ruleset with surrounding whitespace in composed profile.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpRuleSetUpsertInput {
                id: "PublicHttpRs".into(),
                name: "Public HTTP RS".into(),
                category: Some("custom".into()),
                source: "http".into(),
                behavior: "domain".into(),
                format: "yaml".into(),
                url: Some("https://cdn.example.com/rules/public.yaml".into()),
                payload: None,
                interval: Some(86400),
            },
            reply: tx,
        },
    );
    let created_http = rx.blocking_recv().unwrap().unwrap();
    assert!(created_http.created);
    assert_eq!(created_http.ruleset.id, "PublicHttpRs");
    assert_eq!(
        created_http.ruleset.url.as_deref(),
        Some("https://cdn.example.com/rules/public.yaml")
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpRuleSetUpsertInput {
                id: "mcp_custom_ai".into(),
                name: "MCP Custom AI".into(),
                category: Some("ai".into()),
                source: "inline".into(),
                behavior: "domain".into(),
                format: "yaml".into(),
                url: None,
                payload: Some(vec!["+.openai.com".into()]),
                interval: None,
            },
            reply: tx,
        },
    );
    let created_rs = rx.blocking_recv().unwrap().unwrap();
    assert!(created_rs.created);
    assert!(created_rs.undo_snapshot_id.is_some());

    // Create a node + composed profile referencing `  mcp_custom_ai  ` (whitespace-padded).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("RS-Node".into()),
                uri: Some("ss://YWVzLTEyOC1nY206cGFzczEyMw==@198.51.100.30:8388#RS-Node".into()),
                proxy: None,
                yaml: None,
                tags: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let node_id = rx.blocking_recv().unwrap().unwrap().node_id;
    let comp_recipe = crate::domain::ComposedRecipe {
        version: 1,
        nodes: vec![crate::domain::ComposedNode {
            node_id,
            alias: Some("RSNode".into()),
            dialer: None,
        }],
        groups: vec![crate::domain::ComposedGroupSpec {
            name: "Proxy".into(),
            group_type: "select".into(),
            proxies: vec!["RSNode".into(), "DIRECT".into()],
            url: None,
            interval: None,
        }],
        routing: crate::domain::ComposedRouting {
            rules: vec![crate::domain::ComposedRoute {
                ruleset: Some("  mcp_custom_ai  ".into()),
                rule: None,
                target: "Proxy".into(),
                download_proxy: None,
            }],
            fallback: "DIRECT".into(),
            download_proxy: None,
        },
        verge_merge: None,
    };
    let comp_pid = ProfileId::parse("comp-b2").unwrap();
    backend
        .execute_profile(AppCommand::ComposeProfile {
            id: Some(comp_pid.clone()),
            name: "Composed B2".into(),
            recipe: Box::new(comp_recipe),
        })
        .unwrap();

    // Deleting referenced ruleset is blocked cleanly with blocked_by_references=true.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "mcp_custom_ai".into(),
            confirmed: true,
            reply: tx,
        },
    );
    let del_blocked = rx.blocking_recv().unwrap().unwrap();
    assert!(!del_blocked.deleted);
    assert!(del_blocked.blocked_by_references);
    assert!(!del_blocked.references.is_empty());

    // Undoing the ruleset creation is ALSO blocked with Conflict while referenced!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: created_rs.undo_snapshot_id,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    // 5. Deleting built-in and desktop file-backed rulesets is rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "private".into(),
            confirmed: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "DesktopFileRs".into(),
            confirmed: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::PermissionDenied
    );

    // Unreadable composed recipe blocks delete with Conflict.
    let comp_file = backend.profiles.paths().profile_composed_file(comp_pid.as_str());
    let orig_comp_bytes = fs::read(&comp_file).unwrap();
    fs::write(&comp_file, "version: 999\ninvalid: [[\n").unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "PublicHttpRs".into(),
            confirmed: true,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );
    fs::write(&comp_file, orig_comp_bytes).unwrap();

    // 6. Remove composed profile, then test soft confirmation -> delete -> UndoRing restore + drift Conflict!
    backend
        .execute_profile(AppCommand::DeleteProfile { id: comp_pid })
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "mcp_custom_ai".into(),
            confirmed: false,
            reply: tx,
        },
    );
    let del_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!del_preview.deleted);
    assert!(del_preview.needs_confirmation);

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "mcp_custom_ai".into(),
            confirmed: true,
            reply: tx,
        },
    );
    let del_ok = rx.blocking_recv().unwrap().unwrap();
    assert!(del_ok.deleted);
    assert!(del_ok.undo_snapshot_id.is_some());

    // Undo restores `mcp_custom_ai` cleanly.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: del_ok.undo_snapshot_id,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().reverted);
    assert!(
        crate::config::rulesets::load(&paths)
            .unwrap()
            .iter()
            .any(|r| r.id == "mcp_custom_ai")
    );

    // External desktop edit causes UndoRing fingerprint drift Conflict.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RuleSetDelete {
            auth: auth.clone(),
            id: "PublicHttpRs".into(),
            confirmed: true,
            reply: tx,
        },
    );
    let del_http = rx.blocking_recv().unwrap().unwrap();
    assert!(del_http.deleted);
    crate::config::rulesets::upsert(
        &paths,
        crate::domain::RuleSet {
            id: "desktop_drift_rs".into(),
            name: "Desktop Drift".into(),
            category: "custom".into(),
            source: "inline".into(),
            behavior: "domain".into(),
            format: "yaml".into(),
            url: None,
            path: None,
            payload: vec!["+.drift.example.com".into()],
            interval: None,
            builtin: false,
        },
    )
    .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth,
            snapshot_id: del_http.undo_snapshot_id,
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_node_delay_route_compare_and_network_test_config() {
    let (mut backend, dir) = super::tests::test_backend("mcp-b4-b5");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-b4-b5");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // Seed two manual nodes.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("Exit-B4".into()),
                uri: Some("ss://YWVzLTEyOC1nY206cGFzc2I0@198.51.100.40:8388#Exit-B4".into()),
                proxy: None,
                yaml: None,
                tags: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let exit_id = rx.blocking_recv().unwrap().unwrap().node_id;

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeUpsert {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeUpsertInput {
                node_id: None,
                display_name: Some("Relay-B4".into()),
                uri: Some("ss://YWVzLTEyOC1nY206cmVsYXliNA==@198.51.100.41:8388#Relay-B4".into()),
                proxy: None,
                yaml: None,
                tags: None,
                expected_revision: None,
            },
            reply: tx,
        },
    );
    let relay_id = rx.blocking_recv().unwrap().unwrap().node_id;

    // 1. verge_node_delay_test URL guard rejects private/loopback/credentialed URLs.
    for bad_url in [
        "http://127.0.0.1:9090/204",
        "http://10.0.0.1/204",
        "https://user:pass@example.com/204",
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::NodeDelayTest {
                auth: auth.clone(),
                input: crate::mcp::backend::McpNodeDelayTestInput {
                    node_refs: vec![format!("manual:{exit_id}")],
                    url: Some(bad_url.into()),
                    timeout_ms: Some(3000),
                },
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::InvalidInput,
            "expected delay test to reject URL {bad_url}"
        );
    }

    // 2. verge_node_delay_test immediate-error path (missing manual node) returns structured result cleanly offline.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelayTest {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeDelayTestInput {
                node_refs: vec!["manual:deadbeef".into()],
                url: None,
                timeout_ms: Some(2000),
            },
            reply: tx,
        },
    );
    let missing_delay = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(missing_delay.tested_count, 1);
    assert_eq!(missing_delay.reachable_count, 0);
    assert!(!missing_delay.results[0].reachable);
    assert!(missing_delay.results[0].error.is_some());

    // 3. DaemonMcpCommit::RecordNodeDelayMetrics persists metrics to node-metrics.json and sets metrics_saved.
    let exit_ref = format!("manual:{exit_id}");
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeDelayMetrics {
            auth: auth.clone(),
            url: "https://www.gstatic.com/generate_204".into(),
            timeout_ms: 5000,
            items: vec![crate::domain::NodeDelayCompletedItem {
                node_ref: exit_ref.clone(),
                delay_ms: Some(42),
                error: None,
            }],
            metrics: vec![(
                true,
                exit_ref,
                crate::config::NodeMetricsEntry {
                    node_id: exit_id.clone(),
                    dialers: Vec::new(),
                    revision: "rev-b4".into(),
                    ipv4: None,
                    ipv6: None,
                    delay_ms: Some(42),
                    probed_at: 1_766_906_000,
                },
            )],
            reply: tx,
        },
    );
    let delay_committed = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(delay_committed.reachable_count, 1);
    assert!(delay_committed.results[0].metrics_saved);
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&exit_id, &[])
            .and_then(|m| m.delay_ms),
        Some(42)
    );

    // 4. verge_node_compare_routes validation: rejects empty, self-relay, duplicate relays (including manual:<id> form), and concurrency exhaustion.
    for bad_relays in [
        vec![],
        vec![exit_id.clone()],
        vec![format!("manual:{exit_id}")],
        vec![relay_id.clone(), relay_id.clone()],
        vec![relay_id.clone(), format!("manual:{relay_id}")],
    ] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::NodeCompareRoutes {
                auth: auth.clone(),
                input: crate::mcp::backend::McpNodeCompareRoutesInput {
                    node_id: exit_id.clone(),
                    relays: bad_relays,
                },
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    // Saturate shared concurrency guard -> BOTH delay test and route compare reject with Conflict.
    let mut guards = Vec::new();
    while let Ok(g) = super::try_acquire_node_delay_slot(&backend.active_node_delay_jobs) {
        guards.push(g);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeDelayTest {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeDelayTestInput {
                node_refs: vec![format!("manual:{exit_id}")],
                url: None,
                timeout_ms: Some(3000),
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::NodeCompareRoutes {
            auth: auth.clone(),
            input: crate::mcp::backend::McpNodeCompareRoutesInput {
                node_id: exit_id.clone(),
                relays: vec![relay_id.clone()],
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::Conflict
    );
    drop(guards);

    // 5. DaemonMcpCommit::RecordNodeRouteComparisonMetrics uses replace semantics (clears stale metrics on failed re-probe)
    //    and drops routes whose manual relay was deleted mid-flight.
    let mut manual_set = std::collections::HashSet::new();
    manual_set.insert(exit_id.clone());
    manual_set.insert(relay_id.clone());
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeRouteComparisonMetrics {
            auth: auth.clone(),
            node_id: exit_id.clone(),
            manual_node_ids: manual_set.clone(),
            provider: "auto".into(),
            routes: vec![
                super::mcp::CompletedRouteCompareItem {
                    entry: crate::config::NodeMetricsEntry {
                        node_id: exit_id.clone(),
                        dialers: Vec::new(),
                        revision: "rev-b4".into(),
                        ipv4: None,
                        ipv6: None,
                        delay_ms: Some(95),
                        probed_at: 1_766_906_100,
                    },
                    delay_error: None,
                    ip_error: None,
                },
                super::mcp::CompletedRouteCompareItem {
                    entry: crate::config::NodeMetricsEntry {
                        node_id: exit_id.clone(),
                        dialers: vec![relay_id.clone()],
                        revision: "rev-b4".into(),
                        ipv4: None,
                        ipv6: None,
                        delay_ms: Some(38),
                        probed_at: 1_766_906_100,
                    },
                    delay_error: None,
                    ip_error: None,
                },
            ],
            reply: tx,
        },
    );
    let route_out = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(route_out.route_count, 2);
    assert_eq!(route_out.succeeded_count, 2);
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&exit_id, std::slice::from_ref(&relay_id))
            .and_then(|m| m.delay_ms),
        Some(38)
    );

    // Re-probe with failed delay replaces (clears) prior delay_ms instead of inheriting stale value!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeRouteComparisonMetrics {
            auth: auth.clone(),
            node_id: exit_id.clone(),
            manual_node_ids: manual_set.clone(),
            provider: "auto".into(),
            routes: vec![super::mcp::CompletedRouteCompareItem {
                entry: crate::config::NodeMetricsEntry {
                    node_id: exit_id.clone(),
                    dialers: vec![relay_id.clone()],
                    revision: "rev-b4".into(),
                    ipv4: None,
                    ipv6: None,
                    delay_ms: None,
                    probed_at: 1_766_906_200,
                },
                delay_error: Some("timeout".into()),
                ip_error: Some("timeout".into()),
            }],
            reply: tx,
        },
    );
    let failed_reprobe = rx.blocking_recv().unwrap().unwrap();
    assert!(failed_reprobe.routes[0].metrics_saved);
    assert_eq!(
        backend
            .profiles
            .node_metrics()
            .get(&exit_id, std::slice::from_ref(&relay_id))
            .and_then(|m| m.delay_ms),
        None
    );

    // If a manual relay was deleted mid-flight, its route metric is NOT resurrected.
    manual_set.insert("dead1234".into());
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::RecordNodeRouteComparisonMetrics {
            auth: auth.clone(),
            node_id: exit_id.clone(),
            manual_node_ids: manual_set,
            provider: "auto".into(),
            routes: vec![super::mcp::CompletedRouteCompareItem {
                entry: crate::config::NodeMetricsEntry {
                    node_id: exit_id.clone(),
                    dialers: vec!["dead1234".into()],
                    revision: "rev-b4".into(),
                    ipv4: None,
                    ipv6: None,
                    delay_ms: Some(25),
                    probed_at: 1_766_906_300,
                },
                delay_error: None,
                ip_error: None,
            }],
            reply: tx,
        },
    );
    let deleted_relay_out = rx.blocking_recv().unwrap().unwrap();
    assert!(!deleted_relay_out.routes[0].metrics_saved);
    assert!(
        backend
            .profiles
            .node_metrics()
            .get(&exit_id, &["dead1234".to_owned()])
            .is_none()
    );

    // 6. Network Test Config: read presets, add/remove custom site, switch preset, confirm-gated custom HTTPS provider, redaction, and undo!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetNetworkTestConfig(tx),
    );
    let nt_init = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(nt_init.presets.len(), 7);
    assert_eq!(nt_init.ip_provider.active, "auto");

    // Reject private custom site URL & HTTP (non-HTTPS) custom IP provider URL.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkTestConfigInput {
                add_custom_site: Some(crate::mcp::backend::McpAddCustomSiteInput {
                    name: "Local".into(),
                    url: "http://127.0.0.1:8080/health".into(),
                }),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkTestConfigInput {
                custom_ip_provider: Some(crate::mcp::backend::McpCustomIpProviderInput {
                    name: "Insecure HTTP".into(),
                    ipv4_url: "http://ip.example.com/ip".into(),
                    ipv6_url: String::new(),
                    format: Some("plain_text".into()),
                    mapping: None,
                }),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Add valid public custom site + switch preset to cloudflare (low risk, no confirmation needed).
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateNetworkTestConfigInput {
                add_custom_site: Some(crate::mcp::backend::McpAddCustomSiteInput {
                    name: "Example".into(),
                    url: "https://example.com/".into(),
                }),
                ip_provider_active: Some("cloudflare".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let nt_updated = rx.blocking_recv().unwrap().unwrap();
    assert!(nt_updated.applied);
    assert!(!nt_updated.needs_confirmation);
    assert_eq!(nt_updated.current.custom_sites.len(), 1);
    assert_eq!(nt_updated.current.ip_provider.active, "cloudflare");

    // Configuring custom HTTPS IP provider with private path requires confirmation first.
    let custom_input = crate::mcp::backend::McpUpdateNetworkTestConfigInput {
        ip_provider_active: Some("custom".into()),
        custom_ip_provider: Some(crate::mcp::backend::McpCustomIpProviderInput {
            name: "Private IP".into(),
            ipv4_url: "https://ip.example.com/secret-token-path/v4".into(),
            ipv6_url: String::new(),
            format: Some("plain_text".into()),
            mapping: None,
        }),
        confirmed: Some(false),
        ..Default::default()
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth: auth.clone(),
            input: custom_input.clone(),
            reply: tx,
        },
    );
    let custom_preview = rx.blocking_recv().unwrap().unwrap();
    assert!(!custom_preview.applied);
    assert!(custom_preview.needs_confirmation);
    assert_eq!(custom_preview.risk, "high");

    // Re-call with confirmed: true -> applies, redacts secret path on read, and UndoRing reverts cleanly!
    let mut custom_confirmed = custom_input;
    custom_confirmed.confirmed = Some(true);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth: auth.clone(),
            input: custom_confirmed,
            reply: tx,
        },
    );
    let custom_applied = rx.blocking_recv().unwrap().unwrap();
    assert!(custom_applied.applied);
    assert_eq!(custom_applied.current.ip_provider.active, "custom");
    assert_eq!(
        custom_applied.current.ip_provider.custom.ipv4_url,
        "https://ip.example.com/[REDACTED]"
    );
    assert!(!serde_json::to_string(&custom_applied).unwrap().contains("secret-token-path"));

    // Undo reverts active provider back to cloudflare!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: custom_applied.snapshot_id,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().reverted);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetNetworkTestConfig(tx),
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap().ip_provider.active,
        "cloudflare"
    );

    // 7. Enabling an already-saved insecure GUI custom provider via ip_provider_active="custom" is rejected!
    backend.ip_provider_settings.custom.ipv4_url = "http://127.0.0.1:9000/ip".into();
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateNetworkTestConfig {
            auth,
            input: crate::mcp::backend::McpUpdateNetworkTestConfigInput {
                ip_provider_active: Some("custom".into()),
                confirmed: Some(true),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // 8. Custom test site URL with `#token=secret` fragment is redacted on read!
    backend.network_test_sites.push(crate::domain::NetworkTestSite {
        id: "frag-site".into(),
        name: "Frag".into(),
        url: "https://probe.example.com/check#token=frag-secret-b5".into(),
        custom: true,
    });
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetNetworkTestConfig(tx),
    );
    let frag_out = rx.blocking_recv().unwrap().unwrap();
    let frag_site = frag_out
        .custom_sites
        .iter()
        .find(|s| s.id == "frag-site")
        .unwrap();
    assert_eq!(frag_site.url, "[REDACTED_URL]");
    assert!(!serde_json::to_string(&frag_out).unwrap().contains("frag-secret-b5"));

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_v2_status_diagnostics_helper_and_app_settings() {
    let (mut backend, dir) = super::tests::test_backend("mcp-b6");
    backend.config.binary = super::tests::test_validator_binary(&dir, true);
    let socket = unique_sock("mcp-b6");
    let (server, _incoming) = IpcServer::bind(&socket).unwrap();
    let mut tray_state = tray::TrayState::new();
    let (event_tx, _event_rx) = mpsc::channel();
    backend
        .mcp
        .attach_backend(Arc::new(super::mcp::DaemonMcpBackend::new(
            event_tx.clone(),
        )));
    let port = pick_free_port();
    backend
        .execute_profile(AppCommand::UpdateMcpSettings {
            settings: McpSettings {
                enabled: true,
                port,
                access_mode: McpAccessMode::ReadWrite,
                static_token_enabled: true,
            },
        })
        .unwrap();
    let token = backend.mcp.snapshot().static_token.unwrap();
    let auth = backend
        .mcp
        .shared_state()
        .authenticate_bearer(&token)
        .unwrap();

    // Seed TUN failure alert (with controller secret embedded to test redaction),
    // startup config quarantine notice, desktop capabilities, and global hotkey status.
    let secret = backend.config.secret.clone();
    backend.tun_failure_alert = Some(crate::domain::TunFailureAlert {
        id: 7,
        reason: crate::domain::TunFailureReason::RouteConflict,
        initial_detail: format!("route conflict with secret={secret}"),
        last_error: format!("failed token={secret}"),
        attempts: 3,
        backoff_seconds: vec![2, 5, 10],
        occurred_at: 1_766_907_000,
        diagnostics: format!("utun9 conflict ({secret})"),
    });
    backend.startup_config_quarantine = Some(crate::domain::StartupConfigQuarantineNotice {
        backup_dir: dir.join("quarantine").join("2026-12-31").display().to_string(),
        files: vec![
            "profiles/profiles.json".into(),
            dir.join("config").join("settings.json").display().to_string(),
            "../outside/private.json".into(),
        ],
    });
    backend.desktop_capabilities = crate::domain::DesktopCapabilities {
        system_proxy_supported: true,
        desktop_kind: crate::domain::DesktopEnvironmentKind::Gnome,
        detected_desktop: Some("GNOME".into()),
        global_hotkey_uses_portal: true,
    };
    backend.global_hotkey_status = crate::domain::GlobalHotkeyStatus {
        backend: crate::domain::GlobalHotkeyBackendKind::WaylandPortal,
        state: crate::domain::GlobalHotkeyState::Active,
        active_trigger: Some("<Super><Shift>v".into()),
        detail: Some(format!("portal ready ({secret})")),
    };

    // 1. verge_status exposes redacted tun_failure_alert, startup_config_quarantine, desktop_capabilities, global_hotkey_status.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::Status(tx),
    );
    let status = rx.blocking_recv().unwrap().unwrap();
    let alert = status.tun_failure_alert.as_ref().unwrap();
    assert_eq!(alert.reason, "route_conflict");
    assert!(!alert.initial_detail.contains(&secret));
    assert!(!alert.last_error.contains(&secret));
    assert!(!alert.diagnostics.contains(&secret));
    let q = status.startup_config_quarantine.as_ref().unwrap();
    assert_eq!(q.backup_dir, "quarantine/2026-12-31");
    assert_eq!(
        q.files,
        vec![
            "profiles/profiles.json".to_owned(),
            "config/settings.json".to_owned(),
            "private.json".to_owned(),
        ]
    );
    let caps = status.desktop_capabilities.as_ref().unwrap();
    assert_eq!(caps.desktop_kind, "gnome");
    assert!(caps.global_hotkey_uses_portal);
    let hk = status.global_hotkey_status.as_ref().unwrap();
    assert_eq!(hk.backend, "wayland_portal");
    assert_eq!(hk.state, "active");
    assert!(!hk.detail.as_deref().unwrap_or("").contains(&secret));

    // 2. verge_doctor exposes tun_failure_alert & startup_config_quarantine too.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::Doctor(tx),
    );
    let doctor = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(
        doctor.tun_failure_alert.as_ref().unwrap().reason,
        "route_conflict"
    );
    assert_eq!(
        doctor.startup_config_quarantine.as_ref().unwrap().backup_dir,
        "quarantine/2026-12-31"
    );

    // 3. HelperStatus::Incompatible preserves protocol_version and helper_version.
    let helper_mcp = super::mcp::format_helper_status(
        crate::domain::HelperStatus::Incompatible {
            message: format!("mismatch secret={secret}"),
            reason: Some(crate::domain::HelperIncompatibilityReason::ProtocolMismatch),
            protocol_version: Some(2),
            helper_version: Some("0.1.9".into()),
        },
        &secret,
        &[],
    );
    match helper_mcp {
        crate::mcp::backend::McpHelperStatus::Incompatible {
            message,
            reason,
            protocol_version,
            helper_version,
        } => {
            assert!(!message.contains(&secret));
            assert_eq!(reason.as_deref(), Some("protocol_mismatch"));
            assert_eq!(protocol_version, Some(2));
            assert_eq!(helper_version.as_deref(), Some("0.1.9"));
        }
        other => panic!("expected Incompatible helper status, got {other:?}"),
    }

    // 4. App settings v2 fields: accent_color, update_channel, auto_update_checks + UndoRing v2!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateAppSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateAppSettingsInput {
                accent_color: Some("#336699".into()),
                update_channel: Some("beta".into()),
                auto_update_checks: Some(crate::mcp::backend::McpAutomaticChecksPatch {
                    app: Some(false),
                    mihomo: Some(true),
                    tap: None,
                }),
                ..Default::default()
            },
            reply: tx,
        },
    );
    let updated = rx.blocking_recv().unwrap().unwrap();
    assert!(updated.applied);
    assert_eq!(updated.current.accent_color.as_deref(), Some("#336699"));
    assert_eq!(updated.current.update_channel, "beta");
    assert!(!updated.current.auto_update_checks.app);
    assert!(updated.current.auto_update_checks.mihomo);
    assert!(!updated.current.auto_update_checks.tap);
    assert_eq!(
        updated
            .current
            .desktop_capabilities
            .as_ref()
            .unwrap()
            .desktop_kind,
        "gnome"
    );

    // Invalid hex color and invalid update_channel are rejected.
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateAppSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateAppSettingsInput {
                accent_color: Some("not-a-color".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::UpdateAppSettings {
            auth: auth.clone(),
            input: crate::mcp::backend::McpUpdateAppSettingsInput {
                update_channel: Some("nightly".into()),
                ..Default::default()
            },
            reply: tx,
        },
    );
    assert_eq!(
        rx.blocking_recv().unwrap().unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Undo restores accent_color=None, update_channel="stable", auto_update_checks.app=true, mihomo=false!
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::RevertLastChange {
            auth: auth.clone(),
            snapshot_id: updated.snapshot_id,
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().reverted);
    let (tx, rx) = tokio::sync::oneshot::channel();
    super::mcp::handle_task(
        &mut backend,
        &server,
        &mut tray_state,
        &event_tx,
        super::mcp::DaemonMcpTask::GetAppSettings(tx),
    );
    let after_undo = rx.blocking_recv().unwrap().unwrap();
    assert_eq!(after_undo.accent_color, None);
    assert_eq!(after_undo.update_channel, "stable");
    assert!(after_undo.auto_update_checks.app);
    assert!(!after_undo.auto_update_checks.mihomo);

    // 5. External GUI edits to accent_color / update_channel / auto_update_checks trigger UndoRing Conflict.
    for drift_case in ["accent", "channel", "checks"] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::UpdateAppSettings {
                auth: auth.clone(),
                input: crate::mcp::backend::McpUpdateAppSettingsInput {
                    theme: Some("dark".into()),
                    ..Default::default()
                },
                reply: tx,
            },
        );
        let snap = rx.blocking_recv().unwrap().unwrap().snapshot_id;
        let mut drifted = backend.settings.get().clone();
        match drift_case {
            "accent" => drifted.accent_color = Some(crate::domain::AccentColor::parse("#112233").unwrap()),
            "channel" => drifted.update_channel = crate::application::signed_update::Channel::Beta,
            "checks" => drifted.auto_update_checks.tap = true,
            _ => unreachable!(),
        }
        backend.settings.update(drifted).unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        super::mcp::handle_task(
            &mut backend,
            &server,
            &mut tray_state,
            &event_tx,
            super::mcp::DaemonMcpTask::RevertLastChange {
                auth: auth.clone(),
                snapshot_id: snap,
                reply: tx,
            },
        );
        assert_eq!(
            rx.blocking_recv().unwrap().unwrap_err().code,
            ErrorCode::Conflict,
            "expected fingerprint drift Conflict for {drift_case}"
        );
        // Reset theme back to light so next loop iteration always produces a real change.
        let mut reset = backend.settings.get().clone();
        reset.theme = crate::domain::ThemePreference::Light;
        backend.settings.update(reset).unwrap();
    }

    backend.shutdown();
    let _ = fs::remove_dir_all(&dir);
}
