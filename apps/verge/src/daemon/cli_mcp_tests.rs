use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Cursor,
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

use serde_json::{Value, json};

use super::*;
use crate::cli::{CliCommand, CliInvocation, client::DaemonClient, execute_invocation};
use crate::domain::{
    AppCommand, AppCommandOutput, CommandActor, CommandApproval, CommandContext, Connection,
    ConnectionSnapshot, ErrorCode, NetworkSettings, ProfileId, ProfileSource, ProxyDetails,
    ProxyGroup, ProxySnapshot, RuleEntry, RunMode, RuntimeCommand, RuntimeCommandOutput,
    RuntimeCommandResult, SystemProxyCommand, UpdatePolicy,
};
use crate::ipc::{
    ClientMessage, DaemonMessage, IpcServer, IpcServerEvent, PROTOCOL_VERSION, frame,
    protocol::CLI_MCP_V1,
};
use crate::mcp::serve_mcp_io;
use crate::ui::{UiRequest, UiRequestEnvelope, UiResponse, UiResponseEnvelope};

fn unique_sock(tag: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    PathBuf::from(format!("/tmp/vmcp-{tag}-{}-{seq}.sock", std::process::id()))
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
fn mcp_stdio_end_to_end_initialize_list_call_reads_writes_and_errors() {
    let socket = unique_sock("mcp");
    let (server, incoming) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_loop = stop.clone();
    let server_loop = server.clone();

    let server_thread = thread::spawn(move || {
        let mut mode = RunMode::Rule;
        let mut selected_proxy = "HK-01".to_owned();
        let mut merge_yaml = String::new();
        let mut rules = vec![
            RuleEntry {
                kind: "Domain".into(),
                payload: "api.github.com".into(),
                proxy: "DIRECT".into(),
                size: -1,
            },
            RuleEntry {
                kind: "DomainSuffix".into(),
                payload: "github.com".into(),
                proxy: "PROXY".into(),
                size: -1,
            },
            RuleEntry {
                kind: "Match".into(),
                payload: String::new(),
                proxy: "PROXY".into(),
                size: -1,
            },
        ];

        let mut initial = crate::ipc::InitialSnapshot {
            capabilities: vec![CLI_MCP_V1.into()],
            ..Default::default()
        };
        initial.application_settings.data_directory = "/tmp/verge-test".into();

        while !stop_loop.load(Ordering::Acquire) {
            match incoming.recv_timeout(Duration::from_millis(50)) {
                Ok(IpcServerEvent::Connected { conn_id, agent, .. }) => {
                    assert!(agent, "MCP client must connect with agent=true");
                    let _ = server_loop.send(
                        conn_id,
                        ClientMessage::Welcome {
                            protocol_version: PROTOCOL_VERSION,
                            initial: initial.clone(),
                        },
                    );
                }
                Ok(IpcServerEvent::Request { conn_id, envelope }) => {
                    assert_eq!(envelope.context.actor, CommandActor::Agent);
                    let req = envelope.request.clone();
                    let response = match req {
                        UiRequest::Profile(AppCommand::ListProfiles) => UiResponse::Profile {
                            request: AppCommand::ListProfiles,
                            result: Ok(crate::domain::AppCommandResult {
                                output: AppCommandOutput::Profiles {
                                    profiles: vec![
                                        crate::domain::Profile::new(
                                            ProfileId::parse("p1").unwrap(),
                                            "Main",
                                            ProfileSource::Local,
                                            UpdatePolicy::Manual,
                                            1_700_000_000,
                                            None,
                                        )
                                        .unwrap(),
                                    ],
                                    selected: Some(ProfileId::parse("p1").unwrap()),
                                },
                                summary: "Profiles loaded".into(),
                            }),
                        },
                        UiRequest::Profile(AppCommand::GetHelperStatus) => UiResponse::Profile {
                            request: AppCommand::GetHelperStatus,
                            result: Ok(crate::domain::AppCommandResult {
                                output: AppCommandOutput::HelperStatus(
                                    crate::domain::HelperStatus::Ready {
                                        protocol_version: 1,
                                    },
                                ),
                                summary: "Helper status".into(),
                            }),
                        },
                        UiRequest::Profile(AppCommand::GetMergeConfig) => UiResponse::Profile {
                            request: AppCommand::GetMergeConfig,
                            result: Ok(crate::domain::AppCommandResult {
                                output: AppCommandOutput::MergeConfigYaml {
                                    yaml: merge_yaml.clone(),
                                },
                                summary: "Merge config loaded".into(),
                            }),
                        },
                        UiRequest::Profile(AppCommand::PreviewMergeDiff { id, yaml }) => {
                            let result = crate::config::parse_merge_yaml(&yaml).map(|merge| {
                                let changed_keys: Vec<String> =
                                    merge.rules.iter().map(|r| r.key.clone()).collect();
                                let changes = merge
                                    .rules
                                    .iter()
                                    .map(|r| crate::domain::MergeKeyChange {
                                        key: r.key.clone(),
                                        change_kind: "modified".into(),
                                        before: None,
                                        after: Some(format!("{:?}", r.op)),
                                    })
                                    .collect();
                                crate::domain::AppCommandResult {
                                    output: AppCommandOutput::MergePreviewDiff(
                                        crate::domain::MergePreviewDiff {
                                            profile_id: id.clone(),
                                            changed_keys,
                                            changes,
                                            note: "Only modified top-level keys are shown.".into(),
                                        },
                                    ),
                                    summary: "Preview generated".into(),
                                }
                            });
                            UiResponse::Profile {
                                request: AppCommand::PreviewMergeDiff {
                                    id: id.clone(),
                                    yaml: yaml.clone(),
                                },
                                result,
                            }
                        }
                        UiRequest::Profile(AppCommand::UpdateMergeConfig { yaml }) => {
                            assert!(envelope.context.approval.is_some());
                            let result = crate::config::parse_merge_yaml(&yaml).map(|_| {
                                merge_yaml = yaml.clone();
                                crate::domain::AppCommandResult {
                                    output: AppCommandOutput::None,
                                    summary: "Merge updated".into(),
                                }
                            });
                            UiResponse::Profile {
                                request: AppCommand::UpdateMergeConfig { yaml },
                                result,
                            }
                        }
                        UiRequest::Profile(AppCommand::PinConnectionRule { request }) => {
                            assert!(envelope.context.approval.is_some());
                            let built = request.build_rule().unwrap();
                            rules.insert(
                                0,
                                RuleEntry {
                                    kind: "DOMAIN".into(),
                                    payload: request.pattern.clone(),
                                    proxy: request.target.clone(),
                                    size: -1,
                                },
                            );
                            UiResponse::Profile {
                                request: AppCommand::PinConnectionRule { request },
                                result: Ok(crate::domain::AppCommandResult {
                                    output: AppCommandOutput::PinnedRule { rule: built },
                                    summary: "Pinned rule".into(),
                                }),
                            }
                        }
                        UiRequest::Profile(AppCommand::GetRecentLogs { level, limit }) => {
                            UiResponse::Profile {
                                request: AppCommand::GetRecentLogs { level, limit },
                                result: Ok(crate::domain::AppCommandResult {
                                    output: AppCommandOutput::RecentLogs(vec![
                                        crate::domain::LogEvent {
                                            level: "info".into(),
                                            payload: "core ready".into(),
                                        },
                                    ]),
                                    summary: "Logs".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::GetVersion) => UiResponse::Runtime {
                            request: RuntimeCommand::GetVersion,
                            result: Ok(RuntimeCommandResult {
                                output: RuntimeCommandOutput::Version("1.19.1".into()),
                                summary: "Version".into(),
                            }),
                        },
                        UiRequest::Runtime(RuntimeCommand::GetMode) => UiResponse::Runtime {
                            request: RuntimeCommand::GetMode,
                            result: Ok(RuntimeCommandResult {
                                output: RuntimeCommandOutput::Mode(mode),
                                summary: "Mode".into(),
                            }),
                        },
                        UiRequest::Runtime(RuntimeCommand::SetMode { mode: next }) => {
                            assert!(envelope.context.approval.is_some());
                            mode = next;
                            UiResponse::Runtime {
                                request: RuntimeCommand::SetMode { mode: next },
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::Mode(mode),
                                    summary: "Mode updated".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::ListProxyGroups) => {
                            let mut proxies = BTreeMap::new();
                            proxies.insert(
                                "HK-01".into(),
                                ProxyDetails {
                                    kind: "Trojan".into(),
                                    delay: Some(38),
                                    ..Default::default()
                                },
                            );
                            proxies.insert(
                                "JP-01".into(),
                                ProxyDetails {
                                    kind: "VLESS".into(),
                                    delay: Some(64),
                                    ..Default::default()
                                },
                            );
                            UiResponse::Runtime {
                                request: RuntimeCommand::ListProxyGroups,
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::ProxyGroups(ProxySnapshot {
                                        groups: vec![ProxyGroup {
                                            name: "PROXY".into(),
                                            kind: "Selector".into(),
                                            selected: Some(selected_proxy.clone()),
                                            members: vec!["HK-01".into(), "JP-01".into()],
                                        }],
                                        proxies,
                                    }),
                                    summary: "Proxies".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy }) => {
                            assert!(envelope.context.approval.is_some());
                            selected_proxy = proxy.clone();
                            UiResponse::Runtime {
                                request: RuntimeCommand::SelectProxy { group, proxy },
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::None,
                                    summary: "Proxy selected".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::ListRules) => UiResponse::Runtime {
                            request: RuntimeCommand::ListRules,
                            result: Ok(RuntimeCommandResult {
                                output: RuntimeCommandOutput::Rules(rules.clone()),
                                summary: "Rules".into(),
                            }),
                        },
                        UiRequest::Runtime(RuntimeCommand::ListConnections) => {
                            UiResponse::Runtime {
                                request: RuntimeCommand::ListConnections,
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::Connections(ConnectionSnapshot {
                                        upload_total: 1024,
                                        download_total: 4096,
                                        connection_count: 2,
                                        connections: vec![
                                            Connection {
                                                id: "c1".into(),
                                                network: "tcp".into(),
                                                host: "api.github.com".into(),
                                                chains: vec!["PROXY".into(), "HK-01".into()],
                                                rule: "DOMAIN".into(),
                                                rule_payload: "api.github.com".into(),
                                                ..Default::default()
                                            },
                                            Connection {
                                                id: "c2".into(),
                                                network: "tcp".into(),
                                                host: "example.org".into(),
                                                chains: vec!["DIRECT".into()],
                                                rule: "MATCH".into(),
                                                ..Default::default()
                                            },
                                        ],
                                    }),
                                    summary: "Connections".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::GetNetworkSettings) => {
                            UiResponse::Runtime {
                                request: RuntimeCommand::GetNetworkSettings,
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::NetworkSettings(
                                        NetworkSettings {
                                            tun_enabled: false,
                                            dns_enabled: true,
                                            ipv6_enabled: false,
                                        },
                                    ),
                                    summary: "Network".into(),
                                }),
                            }
                        }
                        UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                            proxy,
                            url,
                            timeout_ms,
                        }) => {
                            assert!(envelope.context.approval.is_some());
                            UiResponse::Runtime {
                                request: RuntimeCommand::TestProxyDelay {
                                    proxy,
                                    url,
                                    timeout_ms,
                                },
                                result: Ok(RuntimeCommandResult {
                                    output: RuntimeCommandOutput::Delay(41),
                                    summary: "Delay".into(),
                                }),
                            }
                        }
                        UiRequest::SystemProxy(SystemProxyCommand::GetState) => {
                            UiResponse::SystemProxy {
                                request: SystemProxyCommand::GetState,
                                result: Err(AppError::new(
                                    ErrorCode::CoreUnavailable,
                                    "mocked off",
                                )),
                            }
                        }
                        UiRequest::Optimization(crate::optimization::Command::GetState) => {
                            UiResponse::Optimization {
                                command: crate::optimization::Command::GetState,
                                result: Ok(crate::optimization::Snapshot::default()),
                            }
                        }
                        other => panic!("unexpected IPC request in MCP test: {other:?}"),
                    };
                    let _ = server_loop.send(
                        conn_id,
                        ClientMessage::Response(UiResponseEnvelope::for_request(
                            &envelope, response,
                        )),
                    );
                }
                Ok(IpcServerEvent::Disconnected { conn_id }) => {
                    server_loop.close(conn_id);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    let requests = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1.0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "verge_status", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "verge_connections", "arguments": {"host": "github"}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "verge_explain_rule", "arguments": {"target": "https://api.github.com/user"}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "verge_set_mode", "arguments": {"mode": "global"}}}),
        json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "verge_select_proxy", "arguments": {"group": "PROXY", "proxy": "JP-01"}}}),
        json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "verge_proxies", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "verge_delay_test", "arguments": {"proxy": "JP-01"}}}),
        json!({"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {"name": "verge_add_rule", "arguments": {"rule": "DOMAIN,openai.com,PROXY"}}}),
        json!({"jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": {"name": "verge_merge_preview", "arguments": {"yaml": "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n"}}}),
        json!({"jsonrpc": "2.0", "id": 13, "method": "tools/call", "params": {"name": "verge_merge_apply", "arguments": {"yaml": "rules:\n  - key: tcp-concurrent\n    op: override\n    value: true\n"}}}),
        json!({"jsonrpc": "2.0", "id": 14, "method": "tools/call", "params": {"name": "verge_logs", "arguments": {"level": "info", "limit": 5}}}),
        json!({"jsonrpc": "2.0", "id": 15, "method": "tools/call", "params": {"name": "verge_set_mode", "arguments": {"mode": "rule", "extra": 1}}}),
        json!({"jsonrpc": "2.0", "id": 16, "method": "tools/call", "params": {"name": "verge_install_helper", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 17, "method": "tools/call", "params": {"name": "verge_merge_apply", "arguments": {"yaml": "tcp-concurrent: true\n"}}}),
    ];

    let mut input = String::new();
    for req in &requests {
        input.push_str(&req.to_string());
        input.push('\n');
    }
    input.push_str("{broken json\n");

    let mut output_bytes = Vec::new();
    serve_mcp_io(
        Cursor::new(input.as_bytes()),
        &mut output_bytes,
        Some(socket.clone()),
    )
    .unwrap();

    let output_str = String::from_utf8(output_bytes).unwrap();
    let responses: Vec<Value> = output_str
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).expect("every stdout line must be valid JSON-RPC")
        })
        .collect();

    assert_eq!(responses.len(), 18);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "verge");

    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"], json!({}));

    assert_eq!(responses[2]["id"], 3);
    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 13);
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"].is_boolean())
    );

    assert_eq!(responses[3]["id"], 4);
    assert_eq!(responses[3]["result"]["isError"], false);
    assert_eq!(
        responses[3]["result"]["structuredContent"]["core_version"],
        "1.19.1"
    );

    assert_eq!(responses[4]["id"], 5);
    assert_eq!(
        responses[4]["result"]["structuredContent"]["matched_connections"],
        1
    );

    assert_eq!(responses[5]["id"], 6);
    assert_eq!(responses[5]["result"]["structuredContent"]["matched"], true);
    assert_eq!(
        responses[5]["result"]["structuredContent"]["proxy"],
        "DIRECT"
    );

    assert_eq!(responses[6]["id"], 7);
    assert_eq!(
        responses[6]["result"]["structuredContent"]["mode"],
        "global"
    );

    assert_eq!(responses[7]["id"], 8);
    assert_eq!(
        responses[7]["result"]["structuredContent"]["proxy"],
        "JP-01"
    );

    assert_eq!(responses[8]["id"], 9);
    assert_eq!(
        responses[8]["result"]["structuredContent"]["groups"][0]["selected"],
        "JP-01"
    );

    assert_eq!(responses[9]["id"], 10);
    assert_eq!(responses[9]["result"]["structuredContent"]["delay_ms"], 41);

    assert_eq!(responses[10]["id"], 11);
    assert_eq!(
        responses[10]["result"]["structuredContent"]["rule"],
        "DOMAIN,openai.com,PROXY"
    );

    assert_eq!(responses[11]["id"], 12);
    assert_eq!(
        responses[11]["result"]["structuredContent"]["changed_keys"],
        json!(["tcp-concurrent"])
    );

    assert_eq!(responses[12]["id"], 13);
    assert_eq!(
        responses[12]["result"]["structuredContent"]["applied"],
        true
    );

    assert_eq!(responses[13]["id"], 14);
    assert_eq!(responses[13]["result"]["structuredContent"]["count"], 1);

    assert_eq!(responses[14]["id"], 15);
    assert_eq!(responses[14]["result"]["isError"], true);

    assert_eq!(responses[15]["id"], 16);
    assert_eq!(responses[15]["error"]["code"], -32602);

    assert_eq!(responses[16]["id"], 17);
    assert_eq!(responses[16]["result"]["isError"], true);

    assert_eq!(responses[17]["error"]["code"], -32700);

    stop.store(true, Ordering::Release);
    server_thread.join().unwrap();
    server.shutdown();
    let _ = fs::remove_file(&socket);
}
