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
fn daemon_mcp_v2_update_yaml_preserves_redacted_credentials_and_rejects_unresolved_placeholders() {
    let (mut backend, dir) = super::tests::test_backend("mcp-v2-cred-preserve");
    backend.config.binary = "/usr/bin/true".into();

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
    backend.config.binary = "/usr/bin/true".into();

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
            "rules:\n  - key: authentication\n    op: override\n    value:\n      - \"bob:MERGE_AUTH_SECRET_123\"\n  - key: tuic-server\n    op: override\n    value:\n      users:\n        u1: MERGE_TUIC_SECRET_456\n",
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
            },
        )
        .unwrap();
    // Warm production script cache once so we can verify previews never write or evict it.
    let _ = backend.profiles.merged_yaml(&profile_id).unwrap();

    let compiled_dir = dir.join("profiles/compiled").join(profile_id.as_str());
    let candidates_dir = dir.join("profiles/candidates");
    let mihomo_dir = dir.join("mihomo");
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
    backend.config.binary = "/usr/bin/true".into();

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
    let slow_validator = dir.join("slow-mihomo.sh");
    fs::write(
        &slow_validator,
        format!(
            "#!/bin/sh\ntouch \"{}\"\nsleep 0.25\nexit 0\n",
            marker.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&slow_validator, fs::Permissions::from_mode(0o755)).unwrap();
    }
    backend.config.binary = slow_validator;

    let shared_state = backend.mcp.shared_state();
    let marker_for_thread = marker.clone();
    let revoker = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker_for_thread.exists() && std::time::Instant::now() < deadline {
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
    backend.config.binary = "/usr/bin/true".into();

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
    backend.config.binary = "/usr/bin/false".into();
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
    backend.config.binary = "/usr/bin/true".into();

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
            auth: auth.clone(),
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
    backend.config.binary = "/usr/bin/true".into();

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
    let secondary_id = created.profile_id.clone();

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
            yaml: "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n".into(),
            reply: tx,
        },
    );
    assert!(rx.blocking_recv().unwrap().unwrap().applied);

    // Bounded 5-snapshot ring buffer check!
    let snap = backend.mcp.snapshot();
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
    assert_eq!(backend.profiles.merge().rules.len(), 0);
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
    assert_eq!(backend.mcp.snapshot().undo_history_count, 1);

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
