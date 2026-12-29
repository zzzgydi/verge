//! Exercise the daemon dispatcher, including its background query workers.
use super::*;
#[cfg(unix)]
use crate::domain::{CommandActor, CommandContext};
use crate::domain::{ProfileId, ProfileSource, RunMode, UpdatePolicy};

struct TestDirectory(PathBuf);

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> (TestDirectory, BackendConfig) {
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
        "mixed-port: 0\nmode: rule\nlog-level: warning\nrules: ['MATCH,DIRECT']\ndns:\n  enable: false\n",
    ).unwrap();
    backend.profiles.select(&id).unwrap();
    let mut engine = backend.build_engine(&id, false).unwrap();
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
    for (index, timeout_ms, target_delay_ms) in [(10, 5_000, 2_500), (11, 100, 350)] {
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
            proxy: "DIRECT".into(),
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
        if timeout_ms == 5_000 {
            assert!(
                matches!(result.unwrap().output, RuntimeCommandOutput::Delay(ms) if ms >= 2_000)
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
