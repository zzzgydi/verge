//! Exercise the daemon dispatcher, including its background query workers.
use super::*;
#[cfg(unix)]
use crate::domain::{CommandActor, CommandContext};
use crate::domain::{ProfileId, ProfileSource, RunMode, UpdatePolicy};

pub(super) struct TestDirectory(PathBuf);

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn fixture() -> (TestDirectory, BackendConfig) {
    let dir = TestDirectory(super::tests::temp_socket_dir().join(format!(
        "verge-worker-{}-{}",
        std::process::id(),
        {
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).unwrap();
            nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
        }
    )));
    let config = BackendConfig {
        channel: crate::identity::AppChannel::Stable,
        data_dir: dir.0.clone(),
        binary: dir.0.join("unused-mihomo"),
        manifest: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/mihomo/manifest.json"),
        controller: available_controller().unwrap(),
        secret: "unused-test-secret".into(),
        // Supplying services skips discovery; this test never changes system proxy or TUN.
        services: vec!["Wi-Fi".into()],
        recovery_path: dir.0.join("recovery.json"),
        helper_socket: dir.0.join("unused-helper.sock"),
    };
    (dir, config)
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn first_run_port_conflict_recovers_on_save_and_allows_switching_profiles() {
    let (_dir, mut config) = fixture();
    config.binary = env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN").into();
    let mut backend = Backend::new(config).unwrap();
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let mut settings = crate::domain::CoreNetworkSettings {
        mixed_port: port,
        ..Default::default()
    };
    backend.update_core_network(settings.clone()).unwrap();
    let error = backend.start_first_run_profile().unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert!(error.message.contains(&port.to_string()));
    assert!(backend.engine.is_none());
    assert!(!backend.config.paths().runtime_config_yaml().exists());
    backend.runtime_error = Some(error.clone());
    assert!(backend.initial_snapshot().runtime_settings.is_none());
    assert_eq!(
        backend
            .execute_profile(AppCommand::GetRuntimeSettings)
            .unwrap_err(),
        error
    );
    assert_eq!(
        backend.profiles.network_settings().unwrap().mixed_port,
        port
    );

    settings.mixed_port = available_controller().unwrap().port();
    backend.update_core_network(settings).unwrap();
    assert!(backend.runtime_error.is_none());
    assert!(backend.initial_snapshot().runtime_settings.is_some());
    assert!(backend.engine.is_some());
    let id = ProfileId::parse("imported").unwrap();
    backend
        .profiles
        .import(
            Profile::new(
                id.clone(),
                "Imported",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                0,
                None,
            )
            .unwrap(),
            "mode: rule\nrules: ['MATCH,DIRECT']\n",
        )
        .unwrap();
    backend
        .execute_profile(AppCommand::SelectProfile { id: id.clone() })
        .unwrap();
    assert_eq!(backend.profiles.selected(), Some(&id));
    assert!(backend.engine.is_some());
    backend.shutdown();
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn real_dns_status_follows_the_applied_override_and_profile() {
    use crate::application::RuntimeControl as _;
    let (_dir, mut config) = fixture();
    config.binary = env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN").into();
    let mut backend = Backend::new(config).unwrap();
    let mut settings = crate::domain::CoreNetworkSettings {
        mixed_port: available_controller().unwrap().port(),
        dns_override: true,
        dns_yaml: "enable: true\nenhanced-mode: fake-ip\nnameserver: [127.0.0.1]\n".into(),
        ..Default::default()
    };
    backend.update_core_network(settings.clone()).unwrap();
    backend.start_first_run_profile().unwrap();
    let check = |backend: &mut Backend, expected| {
        let mut query = backend.query_runtime().unwrap();
        assert_eq!(query.network_settings().unwrap().dns_enabled, expected);
        let runtime = &mut backend.engine.as_mut().unwrap().runtime;
        assert_eq!(runtime.network_settings().unwrap().dns_enabled, expected);
    };
    check(&mut backend, true);
    // A saved draft must not change the reported state before restart.
    let mut pending = settings.clone();
    pending.dns_yaml = "enable: false\n".into();
    backend
        .profiles
        .set_network_override(Some(pending))
        .unwrap();
    check(&mut backend, true);
    settings.dns_override = false;
    backend.update_core_network(settings).unwrap();
    check(&mut backend, false);
    backend.shutdown();
}

#[test]
#[cfg(unix)]
fn isolated_queries_and_delay_use_unix_transport() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let (_dir, config) = fixture();
    fs::create_dir_all(config.internal_socket().parent().unwrap()).unwrap();
    let listener = UnixListener::bind(config.internal_socket()).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        for path in [
            "/configs",
            "/proxies",
            "/rules",
            "/providers/proxies",
            "/providers/rules",
            "/configs",
            "/proxies/node/delay?",
        ] {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no Unix request for {path}");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            // On macOS accept can inherit O_NONBLOCK from the polling listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with(&format!("GET {path}")), "{line}");
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            let body = r#"{"mode":"rule","proxies":{},"rules":[],"providers":{},"delay":23}"#;
            // A valid delay result can arrive after the ordinary 2 s controller deadline.
            if path.contains("/delay?") {
                std::thread::sleep(Duration::from_millis(2_500));
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    for command in [
        RuntimeCommand::GetMode,
        RuntimeCommand::ListProxyGroups,
        RuntimeCommand::ListRules,
        RuntimeCommand::ListProviders,
        RuntimeCommand::GetNetworkSettings,
        RuntimeCommand::TestProxyDelay {
            provider: None,
            proxy: "node".into(),
            url: "https://example.invalid".into(),
            timeout_ms: 5_000,
        },
    ] {
        let response = execute_isolated_runtime(
            UiRequest::Runtime(command.clone()),
            config.build_runtime().unwrap(),
        );
        assert!(response_succeeded(&response), "{command:?}: {response:?}");
        if matches!(command, RuntimeCommand::TestProxyDelay { .. }) {
            let UiResponse::Runtime {
                result: Ok(result), ..
            } = response
            else {
                unreachable!()
            };
            assert_eq!(result.output, RuntimeCommandOutput::Delay(23));
        }
    }
    server.join().unwrap();
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn script_failures_only_restore_the_core_after_application() {
    let (_dir, mut config) = fixture();
    config.channel = crate::identity::AppChannel::Dev;
    config.binary = env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN").into();
    let mut backend = Backend::new(config).unwrap();
    let active = ProfileId::parse("active").unwrap();
    let inactive = ProfileId::parse("inactive").unwrap();
    let source = "function main(c,n){if(n==='Broken')c.rules=['BAD-RULE'];return c}";
    for id in [&active, &inactive] {
        backend.profiles.import(
            Profile::new(id.clone(), "Original", ProfileSource::Local, UpdatePolicy::Manual, 0, None).unwrap(),
            "mixed-port: 0\nmode: rule\nlog-level: warning\nrules: ['MATCH,DIRECT']\ndns:\n  enable: false\n",
        ).unwrap();
        backend
            .execute_profile(AppCommand::SetProfileScript {
                id: Some(id.clone()),
                source: Some(source.into()),
            })
            .unwrap();
    }
    backend
        .execute_profile(AppCommand::SelectProfile { id: active.clone() })
        .unwrap();
    let mode = |backend: &mut Backend, command| {
        let response = backend.execute(UiRequest::Runtime(command));
        assert!(response_succeeded(&response), "{response:?}");
        response
    };
    mode(
        &mut backend,
        RuntimeCommand::SetMode {
            mode: RunMode::Global,
        },
    );
    let state = backend.engine.as_ref().unwrap().supervisor.state().clone();
    let runtime_path =
        crate::config::DataPaths::new(&backend.config.data_dir).runtime_config_yaml();
    let runtime = fs::read(&runtime_path).unwrap();
    for scope in [Some(active.clone()), Some(inactive.clone()), None] {
        assert!(
            backend
                .execute_profile(AppCommand::SetProfileScript {
                    id: scope,
                    source: Some("function main(c){c.rules=['BAD-RULE'];return c}".into()),
                })
                .is_err()
        );
        assert_eq!(backend.engine.as_ref().unwrap().supervisor.state(), &state);
        assert_eq!(fs::read(&runtime_path).unwrap(), runtime);
    }
    for id in [&active, &inactive] {
        assert!(
            backend
                .execute_profile(AppCommand::UpdateProfileDetails {
                    id: id.clone(),
                    name: "Broken".into(),
                    source: ProfileSource::Local,
                    update_policy: UpdatePolicy::Manual,
                    user_agent: None,
                })
                .is_err()
        );
        assert_eq!(
            backend
                .profiles
                .list()
                .iter()
                .find(|p| &p.id == id)
                .unwrap()
                .name,
            "Original"
        );
        assert_eq!(backend.engine.as_ref().unwrap().supervisor.state(), &state);
        assert_eq!(fs::read(&runtime_path).unwrap(), runtime);
    }
    assert!(matches!(
        mode(&mut backend, RuntimeCommand::GetMode),
        UiResponse::Runtime {
            result: Ok(crate::domain::RuntimeCommandResult {
                output: RuntimeCommandOutput::Mode(RunMode::Global),
                ..
            }),
            ..
        }
    ));
    // Make the candidate use a different private socket: YAML validation succeeds,
    // but the supervisor's original health endpoint becomes unavailable after apply.
    backend
        .profiles
        .set_internal_socket(backend.config.data_dir.join("control/candidate.sock"));
    for command in [
        AppCommand::SetProfileScript {
            id: Some(active.clone()),
            source: Some("function main(c){c.mode='direct';return c}".into()),
        },
        AppCommand::UpdateProfileDetails {
            id: active.clone(),
            name: "Renamed".into(),
            source: ProfileSource::Local,
            update_policy: UpdatePolicy::Manual,
            user_agent: None,
        },
    ] {
        assert!(backend.execute_profile(command).is_err());
        assert_eq!(fs::read(&runtime_path).unwrap(), runtime);
        assert_eq!(
            backend
                .profiles
                .script(Some(&active))
                .unwrap()
                .active
                .as_deref(),
            Some(source)
        );
        assert_eq!(
            backend
                .profiles
                .list()
                .iter()
                .find(|p| p.id == active)
                .unwrap()
                .name,
            "Original"
        );
        backend
            .engine
            .as_ref()
            .unwrap()
            .supervisor
            .health(Duration::from_secs(1))
            .unwrap();
    }
    backend
        .profiles
        .set_internal_socket(backend.config.internal_socket());
    backend.shutdown();
}

#[test]
#[cfg(unix)]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn daemon_queries_use_internal_socket_with_external_controller_disabled() {
    let (dir, mut config) = fixture();
    config.binary = env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN").into();
    let mut backend = Backend::new(config).unwrap();
    let id = ProfileId::parse("worker-contract").unwrap();
    backend.profiles.import(
        Profile::new(id.clone(), "Worker contract", ProfileSource::Local,
            UpdatePolicy::Manual, 0, None).unwrap(),
        "mixed-port: 0
mode: rule
log-level: warning
proxy-providers:
  Feed:
    type: inline
    payload: [{name: Remote, type: direct}]
proxy-groups:
  - {name: Route, type: select, proxies: [DIRECT], use: [Feed]}
rules: ['MATCH,DIRECT']
dns: {enable: false}
",
    ).unwrap();
    backend.profiles.select(&id).unwrap();
    let mut engine = backend.build_engine(&id, None).unwrap();
    engine.supervisor.start().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine
        .supervisor
        .health(Duration::from_millis(100))
        .is_err()
    {
        assert!(
            Instant::now() < deadline,
            "controller unavailable: {:?}",
            engine.supervisor.logs()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The primary runtime is healthy, while the old TCP controller is closed.
    assert!(
        RuntimeCommandHandler::new(&mut engine.runtime)
            .execute(RuntimeCommand::GetMode)
            .is_ok()
    );
    assert!(std::net::TcpStream::connect(backend.config.controller).is_err());
    backend.engine = Some(engine);
    let socket = dir.0.join("daemon.sock");
    let (server, events) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();
    let mut client = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    crate::ipc::frame::write_message(
        &mut client,
        &crate::ipc::protocol::DaemonMessage::Hello {
            protocol_version: crate::ipc::protocol::PROTOCOL_VERSION,
            app_version: "test".into(),
            maintenance: false,
            channel: "stable".into(),
            agent: false,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let IpcServerEvent::Connected { conn_id, .. } =
        events.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected connected client")
    };
    assert_eq!(conn_id, 1);
    // Tray commands use the same controller and validated profile lifecycle with no GUI.
    for mode in [RunMode::Global, RunMode::Direct, RunMode::Rule] {
        super::tray::execute_inner(&mut backend, &server, TrayCommand::SetMode(mode)).unwrap();
        let response = backend.execute(UiRequest::Runtime(RuntimeCommand::GetMode));
        assert!(
            matches!(response, UiResponse::Runtime { result: Ok(crate::domain::RuntimeCommandResult { output: RuntimeCommandOutput::Mode(actual), .. }), .. } if actual == mode)
        );
    }
    super::tray::execute_inner(
        &mut backend,
        &server,
        TrayCommand::SelectProxy {
            group: "GLOBAL".into(),
            proxy: "DIRECT".into(),
        },
    )
    .unwrap();
    super::tray::execute_inner(&mut backend, &server, TrayCommand::RestartCore).unwrap();
    assert!(
        backend
            .engine
            .as_ref()
            .unwrap()
            .supervisor
            .health(Duration::from_secs(1))
            .is_ok()
    );
    let (tx, rx) = mpsc::channel();
    let mut bus = CommandBus::default();
    let mut jobs = 0;
    let mut proxies = crate::domain::ProxySnapshot::default();
    for (index, command) in [
        RuntimeCommand::GetMode,
        RuntimeCommand::ListProxyGroups,
        RuntimeCommand::ListRules,
        RuntimeCommand::ListProviders,
        RuntimeCommand::GetNetworkSettings,
    ]
    .into_iter()
    .enumerate()
    {
        let envelope = UiRequestEnvelope {
            request_id: index as u64,
            operation_id: index as u64,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Runtime(command.clone()),
        };
        handle_daemon_request(&mut backend, &server, &mut bus, &tx, 1, envelope, &mut jobs);
        assert_eq!(jobs, 1, "query must go through the worker");
        let DaemonEvent::WorkerDone { response, .. } =
            rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected a worker response");
        };
        let UiResponse::Runtime { request, result } = *response else {
            panic!("expected a runtime response");
        };
        assert_eq!(request, command);
        let result = result.unwrap_or_else(|error| panic!("{command:?}: {error}"));
        match command {
            RuntimeCommand::GetMode => {
                assert_eq!(result.output, RuntimeCommandOutput::Mode(RunMode::Rule))
            }
            RuntimeCommand::ListProxyGroups => {
                let RuntimeCommandOutput::ProxyGroups(snapshot) = result.output else {
                    panic!("expected proxy snapshot");
                };
                assert!(snapshot.groups.iter().any(|group| group.name == "GLOBAL"));
                assert_eq!(snapshot.proxies["DIRECT"].kind, "Direct");
                assert_eq!(snapshot.proxies["DIRECT"].udp, Some(true));
                assert_eq!(snapshot.delay_provider("Remote").unwrap(), Some("Feed"));
                proxies = snapshot;
            }
            RuntimeCommand::ListRules => assert!(
                matches!(result.output, RuntimeCommandOutput::Rules(rules) if rules.len() == 1)
            ),
            RuntimeCommand::ListProviders => {
                assert!(matches!(result.output, RuntimeCommandOutput::Providers(_)))
            }
            RuntimeCommand::GetNetworkSettings => assert!(matches!(
                result.output,
                RuntimeCommandOutput::NetworkSettings(_)
            )),
            _ => unreachable!(),
        }
        jobs -= 1;
    }
    // Test the real node-delay endpoint through the same dispatcher, without external traffic.
    // The first succeeds after the old 2 s socket deadline; the second exceeds Mihomo's deadline.
    // The third can only succeed via the provider healthcheck endpoint.
    for (index, proxy, timeout_ms, target_delay_ms, expected_min_ms) in [
        (10, "DIRECT", 5_000, 2_500, Some(2_000)),
        (11, "DIRECT", 100, 350, None),
        (12, "Remote", 5_000, 50, Some(1)),
    ] {
        use std::io::{BufRead, BufReader, Write};
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = target.local_addr().unwrap();
        target.set_nonblocking(true).unwrap();
        let target_server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match target.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            Instant::now() < deadline,
                            "Mihomo did not reach delay target"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(target_delay_ms));
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        });
        let command = RuntimeCommand::TestProxyDelay {
            provider: proxies.delay_provider(proxy).unwrap().map(str::to_owned),
            proxy: proxy.into(),
            url: format!("http://{address}/generate_204"),
            timeout_ms,
        };
        let envelope = UiRequestEnvelope {
            request_id: index,
            operation_id: index,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Runtime(command),
        };
        handle_daemon_request(&mut backend, &server, &mut bus, &tx, 1, envelope, &mut jobs);
        assert_eq!(jobs, 1);
        let result = rx.recv_timeout(Duration::from_secs(8));
        target_server.join().unwrap();
        let DaemonEvent::WorkerDone { response, .. } = result.unwrap() else {
            panic!("expected worker response")
        };
        let UiResponse::Runtime { result, .. } = *response else {
            panic!("expected runtime response")
        };
        if let Some(min_ms) = expected_min_ms {
            assert!(
                matches!(result.unwrap().output, RuntimeCommandOutput::Delay(ms) if ms >= min_ms)
            );
        } else {
            assert_eq!(result.unwrap_err().code, ErrorCode::RequestTimeout);
        }
        jobs -= 1;
    }
    server.shutdown();
    backend.shutdown();
}

#[test]
fn proxy_groups_follow_merged_config_order() {
    let (_dir, config) = fixture();
    let mut backend = Backend::new(config).unwrap();
    let id = ProfileId::parse("order").unwrap();
    backend.profiles.import(Profile::new(id.clone(), "Order", ProfileSource::Local, UpdatePolicy::Manual, 0, None).unwrap(),
        "proxy-groups:\n  - name: Z\n    type: select\n    proxies: [DIRECT]\n  - name: A\n    type: select\n    proxies: [DIRECT]\n").unwrap();
    backend.profiles.select(&id).unwrap();
    let mut response = UiResponse::Runtime {
        request: RuntimeCommand::ListProxyGroups,
        result: Ok(crate::domain::RuntimeCommandResult {
            output: RuntimeCommandOutput::ProxyGroups(crate::domain::ProxySnapshot {
                groups: ["GLOBAL", "A", "Z"]
                    .map(|name| crate::domain::ProxyGroup {
                        name: name.into(),
                        kind: "Selector".into(),
                        selected: None,
                        members: vec![],
                    })
                    .into(),
                ..Default::default()
            }),
            summary: String::new(),
        }),
    };
    backend.order_proxy_groups(&mut response);
    let UiResponse::Runtime {
        result: Ok(result), ..
    } = response
    else {
        unreachable!()
    };
    let RuntimeCommandOutput::ProxyGroups(snapshot) = result.output else {
        unreachable!()
    };
    assert_eq!(
        snapshot
            .groups
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>(),
        ["Z", "A", "GLOBAL"]
    );
}

#[test]
fn order_proxy_groups_enriches_tailscale_exit_node_metadata() {
    let (_dir, config) = fixture();
    let mut backend = Backend::new(config).unwrap();
    let id = ProfileId::parse("ts-meta").unwrap();
    backend
        .profiles
        .import(
            Profile::new(
                id.clone(),
                "TS Meta",
                ProfileSource::Local,
                UpdatePolicy::Manual,
                0,
                None,
            )
            .unwrap(),
            concat!(
                "proxies:\n",
                "  - name: Custom-Tailnet\n",
                "    type: tailscale\n",
                "  - name: Custom-Exit\n",
                "    type: tailscale\n",
                "    exit-node: \"100.64.2.5\"\n",
                "proxy-groups:\n",
                "  - name: Proxy\n",
                "    type: select\n",
                "    proxies: [Custom-Tailnet, Custom-Exit]\n",
            ),
        )
        .unwrap();
    backend.profiles.select(&id).unwrap();
    let mut network = crate::domain::CoreNetworkSettings::default();
    *network.tailscale = crate::domain::TailscaleSettings::from_inputs("verge", "", "").unwrap();
    backend
        .profiles
        .set_network_override(Some(network))
        .unwrap();

    let mut snapshot = crate::domain::ProxySnapshot::default();
    for name in [
        crate::domain::TAILSCALE_PROXY,
        "Custom-Tailnet",
        "Custom-Exit",
    ] {
        snapshot.proxies.insert(
            name.into(),
            crate::domain::ProxyDetails {
                kind: "Tailscale".into(),
                ..Default::default()
            },
        );
    }
    let mut response = UiResponse::Runtime {
        request: RuntimeCommand::ListProxyGroups,
        result: Ok(crate::domain::RuntimeCommandResult {
            output: RuntimeCommandOutput::ProxyGroups(snapshot),
            summary: String::new(),
        }),
    };
    backend.order_proxy_groups(&mut response);
    let UiResponse::Runtime {
        result: Ok(result), ..
    } = response
    else {
        unreachable!()
    };
    let RuntimeCommandOutput::ProxyGroups(snapshot) = result.output else {
        unreachable!()
    };
    assert_eq!(
        snapshot.proxies[crate::domain::TAILSCALE_PROXY].tailscale_exit_node,
        Some(false)
    );
    assert_eq!(
        snapshot.proxies["Custom-Tailnet"].tailscale_exit_node,
        Some(false)
    );
    assert_eq!(
        snapshot.proxies["Custom-Exit"].tailscale_exit_node,
        Some(true)
    );
}

#[test]
#[cfg(unix)]
fn tun_cleanup_does_not_require_a_profile_or_running_controller() {
    use std::{
        os::{
            fd::AsFd,
            unix::net::{UnixListener, UnixStream},
        },
        sync::{Arc, Mutex},
    };
    struct Fake {
        fd: std::os::fd::OwnedFd,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }
    impl verge_helper::TunBackend for Fake {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn descriptor(&self, _: &str) -> Result<std::os::fd::OwnedFd, verge_helper::HelperFailure> {
            Ok(self.fd.as_fd().try_clone_to_owned().unwrap())
        }
        fn enable_tun(
            &mut self,
            _: &verge_helper::ValidatedTun,
        ) -> Result<String, verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("prepare");
            Ok("utun6".into())
        }
        fn activate(&mut self, _: &str, _: bool) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("activate");
            Ok(())
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), verge_helper::HelperFailure> {
            self.calls.lock().unwrap().push("release");
            Ok(())
        }
    }
    let (_directory, config) = fixture();
    let mut backend = Backend::new(config).unwrap();
    let listener = UnixListener::bind(&backend.config.helper_socket).unwrap();
    let calls = Arc::new(Mutex::new(vec![]));
    let (fd, _peer) = UnixStream::pair().unwrap();
    let helper = verge_helper::shared_tun_backend(Fake {
        fd: fd.into(),
        calls: calls.clone(),
    });
    let worker = std::thread::spawn(move || {
        for _ in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            verge_helper::serve_connection(stream, verge_helper::current_uid(), &helper).unwrap();
        }
    });
    let mut lease =
        crate::platform::TunLease::prepare(&backend.config.helper_socket, false).unwrap();
    lease.activate().unwrap();
    backend.tun_lease = Some(lease);
    assert!(backend.engine.is_none());
    backend.stop_tun_after_failure().unwrap();
    assert!(backend.tun_lease.is_none());
    worker.join().unwrap();
    assert_eq!(*calls.lock().unwrap(), ["prepare", "activate", "release"]);
}

#[test]
#[cfg(unix)]
fn slow_provider_update_does_not_block_concurrent_ipc_and_orders_followup_list() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    let (dir, config) = fixture();
    fs::create_dir_all(config.internal_socket().parent().unwrap()).unwrap();
    fs::write(&config.binary, b"dummy").unwrap();
    let dummy_config = dir.0.join("runtime.yaml");
    fs::write(&dummy_config, "mode: rule\n").unwrap();

    let mut backend = Backend::new(config.clone()).unwrap();
    let mihomo_cfg = crate::mihomo::MihomoConfig {
        binary: config.binary.clone(),
        working_dir: dir.0.clone(),
        controller: config.controller,
        secret: config.secret.clone(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(50),
        stop_timeout: Duration::from_secs(1),
        log_capacity: 64,
    };
    let supervisor = crate::mihomo::CoreSupervisor::new(mihomo_cfg, dummy_config).unwrap();
    let runtime = config.build_runtime().unwrap();
    backend.engine = Some(Engine {
        supervisor,
        runtime,
    });

    let listener = UnixListener::bind(config.internal_socket()).unwrap();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let provider_put_started = Arc::new(AtomicBool::new(false));
    let provider_put_finished = Arc::new(AtomicBool::new(false));
    let list_saw_finished = Arc::new(AtomicBool::new(false));
    let put_started_srv = provider_put_started.clone();
    let put_finished_srv = provider_put_finished.clone();
    let list_saw_srv = list_saw_finished.clone();
    let release_srv = release_rx.clone();

    // Serve 4 concurrent Mihomo HTTP requests: 1 slow PUT, 1 fast GET /configs, and 2 GET /providers/*
    let mock_server = std::thread::spawn(move || {
        let mut handles = Vec::new();
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().unwrap();
            let put_started = put_started_srv.clone();
            let put_finished = put_finished_srv.clone();
            let list_saw = list_saw_srv.clone();
            let release = release_srv.clone();
            handles.push(std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                }
                if request_line.starts_with("PUT /providers/rules/slow%2Dfeed") {
                    put_started.store(true, Ordering::SeqCst);
                    let _ = release.lock().unwrap().recv_timeout(Duration::from_secs(5));
                    put_finished.store(true, Ordering::SeqCst);
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                } else if request_line.starts_with("GET /configs") {
                    let body = r#"{"mode":"rule"}"#;
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .unwrap();
                } else if request_line.starts_with("GET /providers/") {
                    if put_finished.load(Ordering::SeqCst) {
                        list_saw.store(true, Ordering::SeqCst);
                    }
                    let body = r#"{"providers":{}}"#;
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                    .unwrap();
                } else {
                    panic!("unexpected mock Mihomo request: {request_line}");
                }
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });

    let socket = dir.0.join("daemon.sock");
    let (server, ipc_events) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();
    let mut client = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    crate::ipc::frame::write_message(
        &mut client,
        &crate::ipc::protocol::DaemonMessage::Hello {
            protocol_version: crate::ipc::protocol::PROTOCOL_VERSION,
            app_version: "test".into(),
            maintenance: false,
            channel: "stable".into(),
            agent: false,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let IpcServerEvent::Connected { conn_id, .. } =
        ipc_events.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected connected client");
    };

    let (event_tx, event_rx) = mpsc::channel();
    let mut bus = CommandBus::default();
    let mut isolated_jobs = 0_usize;

    // 1) Dispatch pipelined UpdateProvider + ListProviders (same operation_id = 1).
    let update_env = UiRequestEnvelope {
        request_id: 1,
        operation_id: 1,
        operation_index: 0,
        operation_len: 2,
        context: CommandContext {
            actor: CommandActor::UserInterface,
            approval: None,
        },
        request: UiRequest::Runtime(RuntimeCommand::UpdateProvider {
            kind: crate::domain::ProviderKind::Rule,
            name: "slow-feed".into(),
        }),
    };
    let followup_list_env = UiRequestEnvelope {
        request_id: 2,
        operation_id: 1,
        operation_index: 1,
        operation_len: 2,
        context: CommandContext {
            actor: CommandActor::UserInterface,
            approval: None,
        },
        request: UiRequest::Runtime(RuntimeCommand::ListProviders),
    };
    handle_daemon_request(
        &mut backend,
        &server,
        &mut bus,
        &event_tx,
        conn_id,
        update_env,
        &mut isolated_jobs,
    );
    handle_daemon_request(
        &mut backend,
        &server,
        &mut bus,
        &event_tx,
        conn_id,
        followup_list_env,
        &mut isolated_jobs,
    );
    assert_eq!(backend.provider_update_jobs, 1);
    assert_eq!(
        isolated_jobs, 0,
        "provider updates must not consume isolated query slots"
    );

    // Wait until the slow PUT actually reached the mock controller.
    let deadline = Instant::now() + Duration::from_secs(2);
    while !provider_put_started.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "slow provider PUT never started");
        std::thread::sleep(Duration::from_millis(5));
    }

    // 2) Dispatch an unrelated GetMode IPC request while UpdateProvider is still blocked.
    let mode_env = UiRequestEnvelope {
        request_id: 3,
        operation_id: 2,
        operation_index: 0,
        operation_len: 1,
        context: CommandContext {
            actor: CommandActor::UserInterface,
            approval: None,
        },
        request: UiRequest::Runtime(RuntimeCommand::GetMode),
    };
    handle_daemon_request(
        &mut backend,
        &server,
        &mut bus,
        &event_tx,
        conn_id,
        mode_env,
        &mut isolated_jobs,
    );
    let DaemonEvent::WorkerDone { response, .. } =
        event_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected concurrent GetMode to finish while UpdateProvider is still blocked");
    };
    isolated_jobs = isolated_jobs.saturating_sub(1);
    assert!(response_succeeded(&response));
    assert!(
        !provider_put_finished.load(Ordering::SeqCst),
        "GetMode must finish before slow UpdateProvider completes"
    );
    assert!(
        !list_saw_finished.load(Ordering::SeqCst),
        "follow-up ListProviders must wait until its UpdateProvider completes"
    );

    // 3) Release the slow provider PUT -> ProviderUpdateDone triggers follow-up ListProviders.
    release_tx.send(()).unwrap();
    let DaemonEvent::ProviderUpdateDone {
        conn_id: done_conn,
        envelope,
        response,
    } = event_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected ProviderUpdateDone");
    };
    assert!(response_succeeded(&response));
    finish_provider_update(
        &mut backend,
        &server,
        &mut bus,
        &event_tx,
        done_conn,
        envelope,
        *response,
        &mut isolated_jobs,
    );
    assert_eq!(backend.provider_update_jobs, 0);

    let DaemonEvent::WorkerDone {
        response: list_resp,
        ..
    } = event_rx.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("expected follow-up ListProviders WorkerDone");
    };
    assert!(response_succeeded(&list_resp));
    assert!(
        list_saw_finished.load(Ordering::SeqCst),
        "follow-up ListProviders must observe completed provider update"
    );
    mock_server.join().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn slow_rule_download_keeps_old_runtime_and_ipc_available() {
    use crate::ipc::frame::{read_message, write_message};
    use std::io::{Read, Write};
    let (dir, mut config) = fixture();
    config.binary = env::var_os("MIHOMO_BIN").unwrap().into();
    let mut backend = Backend::new(config).unwrap();
    let active = ProfileId::parse("old").unwrap();
    let target = ProfileId::parse("next").unwrap();
    let feed = TcpListener::bind("127.0.0.1:0").unwrap();
    let yaml = format!(
        "mode: rule\nmixed-port: 0\nrule-providers:\n  test:\n    type: http\n    behavior: domain\n    format: yaml\n    path: rulesets/slow.yaml\n    proxy: DIRECT\n    url: http://{}/slow.yaml\n    interval: 86400\nrules: ['RULE-SET,test,REJECT', 'MATCH,DIRECT']\n",
        feed.local_addr().unwrap()
    );
    for (id, source, text) in [
        (
            &active,
            ProfileSource::Local,
            "mode: rule\nmixed-port: 0\nrules: ['MATCH,DIRECT']\n",
        ),
        (&target, ProfileSource::Composed, yaml.as_str()),
    ] {
        backend
            .profiles
            .import(
                Profile::new(
                    id.clone(),
                    id.as_str(),
                    source,
                    UpdatePolicy::Manual,
                    0,
                    None,
                )
                .unwrap(),
                text,
            )
            .unwrap();
    }
    backend
        .execute_profile(AppCommand::SelectProfile { id: active.clone() })
        .unwrap();
    let runtime = backend.config.paths().runtime_config_yaml();
    let old = fs::read(&runtime).unwrap();
    let socket = dir.0.join("rules.sock");
    let (server, ipc) = IpcServer::bind(&socket).unwrap();
    server.spawn_accept();
    let mut client = std::os::unix::net::UnixStream::connect(socket).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    write_message(
        &mut client,
        &crate::ipc::DaemonMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            app_version: "test".into(),
            maintenance: false,
            channel: "stable".into(),
            agent: false,
            hotkey_events: false,
            network_events: false,
        },
    )
    .unwrap();
    let IpcServerEvent::Connected { conn_id, .. } =
        ipc.recv_timeout(Duration::from_secs(2)).unwrap()
    else {
        panic!("connection")
    };
    let (tx, rx) = mpsc::channel();
    let mut buses = std::collections::HashMap::from([(conn_id, CommandBus::default())]);
    let mut tray = tray::TrayState::new();
    let mut jobs = 0;
    let request = |request_id: u64, operation_id: u64, command: AppCommand| UiRequestEnvelope {
        request_id,
        operation_id,
        operation_index: (request_id - operation_id) as usize,
        operation_len: if operation_id == 1 { 2 } else { 1 },
        context: CommandContext {
            actor: CommandActor::UserInterface,
            approval: None,
        },
        request: UiRequest::Profile(command),
    };
    let read_reply = |client: &mut std::os::unix::net::UnixStream| {
        let ClientMessage::Response(reply) = read_message(client).unwrap() else {
            panic!("response")
        };
        *reply
    };
    for envelope in [
        request(1, 1, AppCommand::SelectProfile { id: target.clone() }),
        request(2, 1, AppCommand::ListProfiles),
    ] {
        handle_daemon_request(
            &mut backend,
            &server,
            buses.get_mut(&conn_id).unwrap(),
            &tx,
            conn_id,
            envelope,
            &mut jobs,
        );
    }
    feed.set_nonblocking(true).unwrap();
    let pending_download = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            if let Ok((stream, _)) = feed.accept() {
                break stream;
            }
            if let Ok(DaemonEvent::RulesChecked(result)) = rx.try_recv() {
                panic!("premature readiness result {result:?}");
            }
            assert!(
                Instant::now() < deadline,
                "Mihomo did not request the rule set"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut buf = [0u8; 4096];
        assert!(stream.read(&mut buf).unwrap() > 0);
        stream
    };
    let mut stream = pending_download();
    let query = request(3, 3, AppCommand::ListProfiles);
    let pending = backend.rule_job.as_ref().unwrap();
    // A second operation can be waiting to start. Its dependent reads must
    // remain behind that write, while unrelated queries remain dispatchable.
    let ipc_event = |envelope| {
        DaemonEvent::Ipc(IpcServerEvent::Request {
            conn_id,
            envelope: Box::new(envelope),
        })
    };
    let mut write = request(6, 6, AppCommand::SelectProfile { id: active.clone() });
    write.operation_len = 2;
    let mut follow = request(7, 6, AppCommand::ListProfiles);
    follow.operation_len = 2;
    let queue = std::collections::VecDeque::from([ipc_event(write)]);
    assert!(pending.deferred(queue.front().unwrap()));
    assert!(follows_queued_write(&ipc_event(follow), &queue));
    assert!(!follows_queued_write(&ipc_event(query.clone()), &queue));
    assert!(pending.deferred(&ipc_event(request(
        8,
        8,
        AppCommand::CheckUpdate {
            target: crate::domain::UpdateTarget::Tap
        }
    ))));
    assert!(!pending.deferred(&DaemonEvent::RealtimeTick));
    assert!(
        !pending.deferred(&DaemonEvent::Ipc(IpcServerEvent::Request {
            conn_id,
            envelope: Box::new(query.clone())
        }))
    );
    handle_daemon_request(
        &mut backend,
        &server,
        buses.get_mut(&conn_id).unwrap(),
        &tx,
        conn_id,
        query,
        &mut jobs,
    );
    let reply = read_reply(&mut client);
    assert_eq!(reply.request_id, Some(3));
    assert!(
        matches!(reply.response,UiResponse::Profile {result:Ok(AppCommandResult {output:AppCommandOutput::Profiles {selected:Some(ref id),..},..}),..} if id==&active)
    );
    assert_eq!(fs::read(&runtime).unwrap(), old);
    assert!(response_succeeded(
        &backend.execute(UiRequest::Runtime(RuntimeCommand::GetMode))
    ));
    let body = "payload:\n  - '+.example.test'\n";
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    drop(stream);
    let DaemonEvent::RulesChecked(result) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("completion")
    };
    result.as_ref().unwrap();
    rule_job::finish(
        &mut backend,
        &server,
        &mut buses,
        &mut tray,
        &tx,
        &mut jobs,
        result,
    );
    for expected in [1, 2] {
        let reply = read_reply(&mut client);
        assert_eq!(reply.request_id, Some(expected));
        assert!(response_succeeded(&reply.response), "{:?}", reply.response);
    }
    assert_eq!(backend.profiles.selected(), Some(&target));
    let current = fs::read(&runtime).unwrap();
    assert_ne!(current, old);
    let broken = "mode: rule\nrule-providers:\n  bad:\n    type: inline\n    behavior: classical\n    payload: ['BOGUS,x']\nrules: ['RULE-SET,bad,REJECT','MATCH,DIRECT']\n";
    let edit = request(
        4,
        4,
        AppCommand::UpdateProfileYaml {
            id: target.clone(),
            yaml: broken.into(),
        },
    );
    handle_daemon_request(
        &mut backend,
        &server,
        buses.get_mut(&conn_id).unwrap(),
        &tx,
        conn_id,
        edit,
        &mut jobs,
    );
    let DaemonEvent::RulesChecked(result) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("completion")
    };
    assert_eq!(
        result.as_ref().unwrap_err().code,
        ErrorCode::RuleSetsUnavailable
    );
    rule_job::finish(
        &mut backend,
        &server,
        &mut buses,
        &mut tray,
        &tx,
        &mut jobs,
        result,
    );
    assert!(!response_succeeded(&read_reply(&mut client).response));
    assert_eq!(backend.profiles.yaml(&target).unwrap(), yaml);
    assert_eq!(fs::read(&runtime).unwrap(), current);
    assert!(backend.rule_job.is_none());
    // Cold startup queues the GUI subscription until a core is available. Quit
    // cancels even a stalled download without publishing a new runtime.
    backend.stop_mihomo();
    fs::remove_file(
        backend
            .config
            .paths()
            .mihomo_work_dir()
            .join("rulesets/slow.yaml"),
    )
    .unwrap();
    rule_job::start(
        &mut backend,
        &tx,
        &AppCommand::SelectProfile { id: target },
        CommandContext {
            actor: CommandActor::Scheduler,
            approval: None,
        },
        rule_job::Origin::Startup,
    );
    let blocked = pending_download();
    let startup = backend.rule_job.as_ref().unwrap();
    let mut subscribe = request(5, 5, AppCommand::ListProfiles);
    subscribe.request = UiRequest::Runtime(RuntimeCommand::StartRealtime {
        topics: vec![crate::domain::RealtimeTopic::Traffic],
    });
    assert!(startup.deferred(&DaemonEvent::Ipc(IpcServerEvent::Request {
        conn_id,
        envelope: Box::new(subscribe)
    })));
    assert!(!startup.deferred(&DaemonEvent::Tray(TrayCommand::Quit)));
    startup.cancel();
    let DaemonEvent::RulesChecked(result) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
        panic!("cancellation")
    };
    assert!(result.is_err());
    rule_job::finish(
        &mut backend,
        &server,
        &mut buses,
        &mut tray,
        &tx,
        &mut jobs,
        result,
    );
    drop(blocked);
    assert!(backend.rule_job.is_none());
    assert!(backend.engine.is_none());
    assert_eq!(fs::read(&runtime).unwrap(), current);
    backend.shutdown();
    server.shutdown();
}

#[test]
fn first_run_excludes_saved_network_settings_and_previous_backups() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    paths.ensure_private_runtime_dir().unwrap();
    assert!(config.is_first_run());
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::write(
        paths.network_settings_file(),
        r#"{"settings":{"allow_lan":true}}"#,
    )
    .unwrap();
    assert!(!config.is_first_run());
    fs::remove_file(paths.network_settings_file()).unwrap();
    fs::create_dir_all(paths.backups_dir()).unwrap();
    assert!(!config.is_first_run());
}

#[test]
fn failed_retry_of_current_profile_replaces_stale_startup_error() {
    let (_dir, config) = fixture();
    let mut backend = Backend::new(config).unwrap();
    backend.start_first_run_profile().unwrap_err();
    let id = backend.profiles.selected().unwrap().clone();
    backend.runtime_error = Some(AppError::new(ErrorCode::Conflict, "old port conflict"));
    let err = backend.select_and_start(&id, None).unwrap_err();
    assert_eq!(backend.runtime_unavailable(), err);
    assert_eq!(backend.profiles.selected(), Some(&id));
}

#[test]
fn backend_init_quarantines_incompatible_profiles_manifest_without_touching_siblings_or_legacy() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.profile_dir("alpha")).unwrap();
    fs::write(
        paths.profiles_manifest_file(),
        r#"{"version":1,"selected":"alpha","profiles":[]}"#,
    )
    .unwrap();
    let sibling_source = paths.profile_source_file("alpha");
    fs::write(&sibling_source, "proxies: []\nrules: []\n").unwrap();
    let legacy_profiles_yaml = config.data_dir.join("profiles.yaml");
    fs::write(&legacy_profiles_yaml, "legacy: profiles\n").unwrap();
    let legacy_manifest = config.data_dir.join("manifest.json");
    fs::write(&legacy_manifest, r#"{"legacy":true}"#).unwrap();

    let mut backend = Backend::new(config.clone()).expect("backend should quarantine and start");
    assert!(backend.profiles.list().is_empty());
    assert!(backend.profiles.selected().is_none());

    let notice = backend
        .initial_snapshot()
        .startup_config_quarantine
        .expect("quarantine notice should be recorded");
    assert_eq!(notice.files, vec!["profiles/profiles.json".to_string()]);
    let backup_root = PathBuf::from(&notice.backup_dir);
    assert!(backup_root.starts_with(paths.backups_dir()));
    assert_eq!(
        fs::read_to_string(backup_root.join("profiles/profiles.json")).unwrap(),
        r#"{"version":1,"selected":"alpha","profiles":[]}"#
    );
    assert!(!paths.profiles_manifest_file().exists());
    assert!(!config.is_first_run());
    let reopened = Backend::new(config.clone()).unwrap();
    assert!(reopened.startup_config_quarantine.is_none());
    assert!(!reopened.config.is_first_run());
    // Sibling profile source and non-conflicting legacy root files remain untouched.
    assert_eq!(
        fs::read_to_string(&sibling_source).unwrap(),
        "proxies: []\nrules: []\n"
    );
    assert_eq!(
        fs::read_to_string(&legacy_profiles_yaml).unwrap(),
        "legacy: profiles\n"
    );
    assert_eq!(
        fs::read_to_string(&legacy_manifest).unwrap(),
        r#"{"legacy":true}"#
    );
    backend.shutdown();
}

#[test]
fn backend_init_tolerates_unknown_extra_fields_on_recognized_versions_without_quarantine() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::create_dir_all(paths.profiles_dir()).unwrap();
    fs::create_dir_all(paths.runtime_dir()).unwrap();

    fs::write(
        paths.profiles_manifest_file(),
        r#"{"version":2,"selected":null,"profiles":[],"future_manifest_flag":true}"#,
    )
    .unwrap();
    fs::write(
        paths.nodes_file(),
        r#"{"version":1,"revision":3,"future_root_field":"ignored","nodes":[{"node_id":"1a2b3c4d","display_name":"HK","proxy":{"type":"socks5","server":"1.2.3.4","port":1080},"content_fp":"sha256:stale","auto_name":"SOCKS5","extra_node_meta":42,"created_at":10,"updated_at":20}],"hidden_refs":[]}"#,
    )
    .unwrap();
    fs::write(
        paths.node_metrics_file(),
        r#"{"version":1,"extra_metrics_root":true,"entries":[{"node_id":"1a2b3c4d","revision":"rev1","delay_ms":42,"probed_at":100,"extra_entry":true,"ipv4":{"ip":"1.1.1.1","probed_at":100,"provider_id":"ipwho","extra_ip":"ignored"}}]}"#,
    )
    .unwrap();
    fs::write(
        paths.settings_file(),
        r#"{"version":1,"extra_settings_root":1,"settings":{"language":"zh-CN","future_ui_flag":true}}"#,
    )
    .unwrap();
    fs::write(
        paths.network_settings_file(),
        r#"{"version":1,"extra_net_root":true,"settings":{"allow_lan":true,"future_net_flag":true,"tailscale":{"enabled":false,"future_ts_flag":true},"external_controller":{"enabled":false,"future_ec_flag":true}}}"#,
    )
    .unwrap();

    let mut backend =
        Backend::new(config).expect("extra unknown fields on known versions must load");
    assert!(
        backend
            .initial_snapshot()
            .startup_config_quarantine
            .is_none(),
        "unknown extra fields on recognized versions must NOT trigger quarantine"
    );
    assert!(
        !paths.backups_dir().exists(),
        "backups dir must not be created when no file was quarantined"
    );
    assert_eq!(backend.settings.get().language, "zh-CN");
    let nodes = backend.profiles.nodes().list();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].node_id, "1a2b3c4d");
    assert!(nodes[0].content_fp.starts_with("sha256:"));
    assert_ne!(nodes[0].content_fp, "sha256:stale");
    assert!(backend.profiles.network_override().unwrap().allow_lan);
    backend.shutdown();
}

#[test]
fn backend_init_quarantines_only_invalid_nodes_json_preserving_profiles_and_settings() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::create_dir_all(paths.profiles_dir()).unwrap();

    // Healthy v2 manifest with one profile (not selected so Mihomo is not launched).
    fs::write(
        paths.profiles_manifest_file(),
        r#"{"version":2,"selected":null,"profiles":[{"id":"daily","name":"Daily","source":{"type":"local"},"updated_at":100,"update_policy":{"type":"manual"}}]}"#,
    )
    .unwrap();
    fs::write(
        paths.settings_file(),
        r#"{"version":1,"settings":{"language":"zh-CN"}}"#,
    )
    .unwrap();
    // Invalid node_id in nodes.json.
    let bad_nodes = r#"{"version":1,"revision":1,"nodes":[{"node_id":"nd_legacy_id","proxy":{"type":"socks5","server":"1.2.3.4","port":1080},"created_at":1,"updated_at":1}],"hidden_refs":[]}"#;
    fs::write(paths.nodes_file(), bad_nodes).unwrap();

    let mut backend = Backend::new(config).expect("backend should quarantine only nodes.json");
    let notice = backend
        .initial_snapshot()
        .startup_config_quarantine
        .expect("quarantine notice");
    assert_eq!(notice.files, vec!["profiles/nodes.json".to_string()]);
    assert_eq!(
        fs::read_to_string(PathBuf::from(&notice.backup_dir).join("profiles/nodes.json")).unwrap(),
        bad_nodes
    );
    assert!(!paths.nodes_file().exists());
    // Healthy profiles.json and settings.json preserved intact!
    assert_eq!(backend.profiles.list().len(), 1);
    assert_eq!(backend.profiles.list()[0].name, "Daily");
    assert_eq!(backend.settings.get().language, "zh-CN");
    assert!(backend.profiles.nodes().list().is_empty());
    backend.shutdown();
}

#[test]
fn backend_init_quarantines_corrupt_config_json_stores_and_supports_dismiss() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::create_dir_all(paths.runtime_dir()).unwrap();

    fs::write(paths.settings_file(), "{not-json").unwrap();
    fs::write(
        paths.network_test_sites_file(),
        r#"{"version":99,"sites":[]}"#,
    )
    .unwrap();
    fs::write(paths.automation_file(), "corrupt automation").unwrap();
    fs::write(paths.mcp_state_file(), r#"{"version":99}"#).unwrap();
    let healthy_ip =
        r#"{"version":1,"settings":{"preferred_provider_id":null,"enabled_providers":[]}}"#;
    fs::write(paths.ip_provider_file(), healthy_ip).unwrap();

    let mut backend = Backend::new(config).expect("backend should quarantine corrupt json stores");
    let notice = backend
        .initial_snapshot()
        .startup_config_quarantine
        .expect("quarantine notice");
    assert_eq!(
        notice.files,
        vec![
            "config/settings.json".to_string(),
            "runtime/mcp-state.json".to_string(),
            "config/test-sites.json".to_string(),
            "config/automation.json".to_string(),
        ]
    );
    let backup_root = PathBuf::from(&notice.backup_dir);
    for rel in &notice.files {
        assert!(backup_root.join(rel).is_file(), "missing backup for {rel}");
    }
    // Healthy sibling config file untouched!
    assert_eq!(
        fs::read_to_string(paths.ip_provider_file()).unwrap(),
        healthy_ip
    );

    // Dismissing clears the startup notice for subsequent snapshots.
    let result = backend
        .execute_profile_with_context(
            AppCommand::DismissStartupConfigQuarantine,
            crate::domain::CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
        )
        .unwrap();
    assert_eq!(result.output, AppCommandOutput::None);
    assert!(
        backend
            .initial_snapshot()
            .startup_config_quarantine
            .is_none()
    );
    backend.shutdown();
}

#[test]
#[cfg(unix)]
fn backend_init_never_quarantines_on_permission_denied_io_error() {
    use std::os::unix::fs::PermissionsExt;

    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    let settings = paths.settings_file();
    fs::write(
        &settings,
        r#"{"version":1,"settings":{"language":"zh-CN"}}"#,
    )
    .unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o000)).unwrap();

    let result = Backend::new(config);
    // Restore permissions before asserting so TempDir cleanup always succeeds.
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap();

    assert!(result.is_err(), "PermissionDenied must return fatal error");
    assert!(
        settings.is_file(),
        "PermissionDenied must NEVER move or delete user config file"
    );
    assert!(
        !paths.backups_dir().exists(),
        "PermissionDenied must NEVER create backups directory"
    );
}

#[test]
fn daemon_startup_error_file_round_trips_and_redacts_secrets() {
    let (dir, _config) = fixture();
    assert_eq!(read_daemon_startup_error(&dir.0), None);
    record_daemon_startup_error(
        &dir.0,
        "failed loading https://user:pass@example.com/sub?token=xyz\nPermissionDenied",
    );
    let read_back = read_daemon_startup_error(&dir.0).expect("startup error stored");
    assert!(!read_back.contains("example.com"));
    assert!(!read_back.contains('\n'));
    assert!(read_back.contains("PermissionDenied"));
    clear_daemon_startup_error(&dir.0);
    assert_eq!(read_daemon_startup_error(&dir.0), None);
}

#[test]
fn backend_init_quarantines_empty_secret_account_in_network_settings() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    let bad_net = r#"{"version":1,"secret_account":"","settings":{"allow_lan":true}}"#;
    fs::write(paths.network_settings_file(), bad_net).unwrap();

    let mut backend = Backend::new(config).expect("empty secret_account must be quarantined");
    let notice = backend
        .initial_snapshot()
        .startup_config_quarantine
        .expect("quarantine notice");
    assert_eq!(
        notice.files,
        vec!["config/settings-network.json".to_string()]
    );
    assert!(!paths.network_settings_file().exists());
    assert!(backend.profiles.network_override().is_none());
    backend.shutdown();
}

#[test]
fn backend_init_tolerates_unknown_fields_in_pipeline_rulesets_lock_and_large_pipeline() {
    let (_dir, config) = fixture();
    let paths = config.paths();
    fs::create_dir_all(paths.config_dir()).unwrap();
    fs::create_dir_all(paths.profiles_dir()).unwrap();

    // Valid v1 global-pipeline.yaml with unknown root field AND >4 MiB of comments (writer-aligned).
    let mut big_pipeline = String::from("version: 1\nui-metadata: true\nsteps: []\n");
    let comment_line = "# ".to_owned() + &"x".repeat(1020) + "\n";
    while big_pipeline.len() < 4 * 1024 * 1024 + 64 * 1024 {
        big_pipeline.push_str(&comment_line);
    }
    fs::write(paths.global_pipeline_file(), &big_pipeline).unwrap();

    // Valid v1 custom rulesets.json with extra fields at root and entry level.
    fs::write(
        paths.config_dir().join("rulesets.json"),
        r#"{"version":1,"extra_catalog_flag":true,"rulesets":[{"id":"custom-extra","name":"Custom","source":"inline","behavior":"classical","format":"yaml","payload":["DOMAIN,example.com"],"extra_entry_meta":123}]}"#,
    )
    .unwrap();
    let loaded_rulesets = crate::config::rulesets::load(&paths)
        .expect("custom ruleset entry with extra unknown fields must load cleanly");
    assert!(loaded_rulesets.iter().any(|r| r.id == "custom-extra"));

    let mut backend = Backend::new(config)
        .expect("valid large v1 pipeline with extra fields must not quarantine");
    assert!(
        backend
            .initial_snapshot()
            .startup_config_quarantine
            .is_none(),
        "valid large pipeline with extra fields must NOT be quarantined"
    );
    assert!(paths.global_pipeline_file().is_file());
    backend.shutdown();
}

#[test]
fn single_instance_lock_distinguishes_io_error_from_contention() {
    let (dir, _config) = fixture();
    let paths = DataPaths::new(&dir.0);
    fs::create_dir_all(paths.daemon_lock()).unwrap();
    // Putting a directory at `runtime/verge.lock` triggers an I/O failure, NOT Conflict!
    let err = SingleInstance::acquire(&dir.0).expect_err("directory at lock path must fail");
    assert_ne!(
        err.code,
        ErrorCode::Conflict,
        "lock I/O failure must not be misclassified as AlreadyRunning Conflict"
    );
}
