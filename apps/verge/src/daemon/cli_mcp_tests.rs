use std::{
    collections::HashMap,
    fs,
    os::unix::net::UnixStream,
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
    ClientMessage, DaemonMessage, IpcServer, IpcServerEvent, PROTOCOL_VERSION, frame,
    protocol::CLI_MCP_V1,
};
use crate::ui::{UiRequest, UiRequestEnvelope, UiResponse};

fn unique_sock(tag: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    PathBuf::from(format!("/tmp/vmcp-{tag}-{}-{seq}.sock", std::process::id()))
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
        .set_merge_yaml(
            "rules:\n  - key: rules\n    op: prepend\n    items:\n      - DOMAIN,keep-me.example.com,DIRECT\n",
        )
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
    let mut gui_stream = UnixStream::connect(&socket).unwrap();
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
                        envelope,
                        &mut isolated_jobs,
                    );
                }
                Ok(IpcServerEvent::Disconnected { conn_id }) => {
                    server_loop.close(conn_id);
                    buses.remove(&conn_id);
                    backend.optimization_connections.remove(&conn_id);
                    backend.agent_connections.remove(&conn_id);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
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
            yaml: "rules:\n  - key: mixed-port\n    op: override\n    value: 9999\n".into(),
        }),
        UiRequest::Profile(AppCommand::UpdateMergeConfig {
            yaml: "rules:\n  - key: dns\n    op: override\n    value:\n      enable: true\n".into(),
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

    let mut raw_agent = UnixStream::connect(&socket).unwrap();
    raw_agent
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    frame::write_message(
        &mut raw_agent,
        &DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version: "rogue".into(),
            maintenance: false,
            channel: current_channel.id().into(),
            agent: true,
        },
    )
    .unwrap();
    let _: ClientMessage = frame::read_message(&mut raw_agent).unwrap();

    for (idx, req) in forbidden_requests.into_iter().enumerate() {
        frame::write_message(
            &mut raw_agent,
            &DaemonMessage::Request(UiRequestEnvelope {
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
            }),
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
        &DaemonMessage::Request(UiRequestEnvelope {
            request_id: 99,
            operation_id: 99,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Profile(AppCommand::UpdateMergeConfig {
                yaml: "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n".into(),
            }),
        }),
    )
    .unwrap();
    let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
        panic!("expected response");
    };
    assert!(matches!(
        env.response,
        UiResponse::Profile { result: Err(ref e), .. } if e.code == ErrorCode::PermissionDenied
    ));

    // Unknown top-level Merge key must be rejected with ValidationFailed without clearing saved rules.
    frame::write_message(
        &mut raw_agent,
        &DaemonMessage::Request(UiRequestEnvelope {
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
                yaml: "tcp-concurrent: true\n".into(),
            }),
        }),
    )
    .unwrap();
    let ClientMessage::Response(env) = frame::read_message(&mut raw_agent).unwrap() else {
        panic!("expected response");
    };
    assert!(matches!(
        env.response,
        UiResponse::Profile { result: Err(ref e), .. } if e.code == ErrorCode::ValidationFailed
    ));
    let saved_merge = agent.profile_read(AppCommand::GetMergeConfig).unwrap();
    let AppCommandOutput::MergeConfigYaml { yaml: saved_yaml } = saved_merge.output else {
        panic!("expected saved merge yaml");
    };
    assert!(saved_yaml.contains("keep-me.example.com"));

    // Merge preview diff must only include changed keys and must never expose proxy credentials.
    let mut preview_out = Vec::new();
    execute_invocation(
        &CliInvocation {
            json: true,
            socket: Some(socket.clone()),
            command: CliCommand::MergePreview {
                input: crate::cli::MergeInput::Inline(
                    "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n".into(),
                ),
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
    server.shutdown();
    drop(backend);
    let _ = fs::remove_file(&socket);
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
        .clone()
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
        "rules:\n  - key: dns\n    op: override\n    value:\n      enable: true\n",
        "rules:\n  - key: tun\n    op: override\n    value:\n      enable: true\n",
        "rules:\n  - key: mixed-port\n    op: override\n    value: 9999\n",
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
            "rules:\n  - key: proxies\n    op: prepend\n    items:\n      - name: PrivateMergeNode\n        type: ss\n        server: 9.9.9.9\n        port: 443\n        cipher: aes-128-gcm\n        password: MergeInlineSecret42\n",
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
            yaml: "rules:\n  - key: authentication\n    op: remove\n".into(),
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
    assert_eq!(auth_change.change_kind, "removed");
    assert_eq!(auth_change.before.as_deref(), Some("[REDACTED]"));
    assert_eq!(auth_change.after, None);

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
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_rw.clone(),
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            yaml: rogue_dns_yaml.into(),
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
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_rw.clone(),
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            yaml: safe_updated_yaml.into(),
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
            auth: auth_rw.clone(),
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
    super::mcp::handle_commit(
        &mut backend,
        &server,
        &mut tray_state,
        super::mcp::DaemonMcpCommit::UpdateProfileYaml {
            auth: auth_gen1,
            profile_id: base_id.clone(),
            profile_name: "Base Profile".into(),
            yaml: safe_updated_yaml.into(),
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
