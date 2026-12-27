use super::*;

// Stateful OS boundary: command success need not imply that the OS applied it.
struct SimulatedNetwork {
    services: Vec<SystemProxyServiceState>,
    calls: Vec<Vec<String>>,
    ignore_writes: bool,
    fail_write: Option<usize>,
    writes: usize,
}

impl sysproxy::macos::CommandRunner for SimulatedNetwork {
    fn run(&mut self, args: &[&str]) -> io::Result<std::process::Output> {
        use std::os::unix::process::ExitStatusExt as _;
        self.calls
            .push(args.iter().map(|s| s.to_string()).collect());
        let command = args[0];
        let write = command.starts_with("-set");
        if write {
            self.writes += 1;
            if self.fail_write == Some(self.writes) {
                return Ok(std::process::Output {
                    status: std::process::ExitStatus::from_raw(256),
                    stdout: Vec::new(),
                    stderr: b"injected write failure".to_vec(),
                });
            }
        }
        let service = self
            .services
            .iter_mut()
            .find(|s| s.service == args[1])
            .unwrap();
        let stdout = if write && self.ignore_writes {
            String::new()
        } else if command.contains("autoproxy") {
            match command {
                "-getautoproxyurl" => format!(
                    "URL: {}\nEnabled: {}\n",
                    service.auto_proxy.url.as_deref().unwrap_or("(null)"),
                    if service.auto_proxy.enabled {
                        "Yes"
                    } else {
                        "No"
                    }
                ),
                "-setautoproxyurl" => {
                    service.auto_proxy.url = (args[2] != "\"\"").then(|| args[2].to_string());
                    service.auto_proxy.enabled = true;
                    String::new()
                }
                "-setautoproxystate" => {
                    service.auto_proxy.enabled = args[2] == "on";
                    String::new()
                }
                _ => panic!("unexpected command {command}"),
            }
        } else if command.contains("bypass") {
            if write {
                service.bypass = args[2..]
                    .iter()
                    .filter(|s| **s != "Empty")
                    .map(|s| s.to_string())
                    .collect();
                String::new()
            } else if service.bypass.is_empty() {
                format!(
                    "There aren't any bypass domains set on {}.\n",
                    service.service
                )
            } else {
                service.bypass.join("\n")
            }
        } else {
            let protocol = if command.contains("secureweb") {
                &mut service.secure_web
            } else if command.contains("socks") {
                &mut service.socks
            } else {
                &mut service.web
            };
            if !write {
                output(
                    protocol.enabled,
                    &protocol.endpoint.host,
                    protocol.endpoint.port,
                )
            } else {
                if command.ends_with("state") {
                    protocol.enabled = args[2] == "on";
                } else {
                    protocol.endpoint =
                        ProxyEndpoint::new(args[2], args[3].parse().unwrap()).unwrap();
                    protocol.enabled = true;
                }
                String::new()
            }
        };
        Ok(std::process::Output {
            status: std::process::ExitStatus::from_raw(0),
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
        })
    }
}

fn fixture(
    port: u16,
    enabled: bool,
) -> (
    TestDir,
    MacSystemProxy<SimulatedNetwork>,
    Vec<String>,
    SystemProxyTarget,
) {
    let dir = TestDir::new();
    let services: Vec<String> = (0..4).map(|i| format!("Service {i}")).collect();
    let state = services
        .iter()
        .map(|service| {
            let protocol = ProxyProtocolState {
                enabled,
                endpoint: ProxyEndpoint::new("127.0.0.1", port).unwrap(),
            };
            SystemProxyServiceState {
                service: service.clone(),
                web: protocol.clone(),
                secure_web: protocol.clone(),
                socks: protocol,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec!["localhost".into()],
            }
        })
        .collect();
    let proxy = MacSystemProxy::new(
        SimulatedNetwork {
            services: state,
            calls: Vec::new(),
            ignore_writes: false,
            fail_write: None,
            writes: 0,
        },
        dir.0.join("recovery.json"),
    );
    let target = SystemProxyTarget::Manual {
        endpoint: ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
        bypass: vec!["localhost".into()],
    };
    (dir, proxy, services, target)
}

#[test]
fn four_service_enable_reuses_transaction_snapshot_and_only_writes_switches() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    let (previous, actual) = proxy.configure_with_snapshot(&services, &target).unwrap();
    assert_eq!(previous.services, original);
    assert!(target.matches(&actual));
    assert_eq!(
        read_recovery(&proxy.recovery_path).unwrap().services,
        original
    );
    assert_eq!(
        proxy.runner.calls.len(),
        52,
        "40 reads + 12 switch writes; formerly 92 calls"
    );
    assert_eq!(proxy.runner.writes, 12);
    assert!(
        proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[0].starts_with("-set"))
            .all(|c| c[0].ends_with("state"))
    );

    let original_record = fs::read(&proxy.recovery_path).unwrap();
    proxy.runner.calls.clear();
    proxy.runner.writes = 0;
    let (_, actual) = proxy.configure_with_snapshot(&services, &target).unwrap();
    assert!(target.matches(&actual));
    assert_eq!(
        proxy.runner.calls.len(),
        40,
        "idempotent enable still verifies OS state"
    );
    assert_eq!(proxy.runner.writes, 0);
    assert_eq!(fs::read(&proxy.recovery_path).unwrap(), original_record);
    assert_eq!(proxy.disable(&services).unwrap().services, original);
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn normal_disable_only_restores_changed_fields_and_verifies_all_services() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    proxy.configure(&services, &target).unwrap();
    proxy.runner.calls.clear();
    proxy.runner.writes = 0;
    assert_eq!(proxy.disable(&services).unwrap().services, original);
    assert_eq!(proxy.runner.calls.len(), 52, "40 reads + 12 switch writes");
    assert_eq!(proxy.runner.writes, 12);
    assert!(
        proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[0].starts_with("-set"))
            .all(|c| c[0].ends_with("state"))
    );
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn normal_disable_preserves_recovery_when_delta_write_does_not_apply() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    proxy.configure(&services, &target).unwrap();
    proxy.runner.ignore_writes = true;
    assert!(proxy.disable(&services).is_err());
    assert!(proxy.recovery_path.exists());
    proxy.runner.ignore_writes = false;
    assert!(!proxy.disable(&services).unwrap().unified_enabled());
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn normal_disable_restores_external_changes_and_retries_each_failed_write() {
    for fail in 1..=12 {
        let (_dir, mut proxy, services, target) = fixture(7897, false);
        let original = proxy.runner.services.clone();
        proxy.configure(&services, &target).unwrap();
        let record = fs::read(&proxy.recovery_path).unwrap();
        proxy.runner.writes = 0;
        proxy.runner.fail_write = Some(fail);
        assert!(proxy.disable(&services).is_err());
        assert_eq!(fs::read(&proxy.recovery_path).unwrap(), record);
        proxy.runner.fail_write = None;
        assert_eq!(proxy.disable(&services).unwrap().services, original);
        assert!(!proxy.recovery_path.exists());
    }
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    proxy.configure(&services, &target).unwrap();
    for state in &mut proxy.runner.services {
        state.web.endpoint.port = 9999;
        state.auto_proxy = AutoProxyState {
            enabled: true,
            url: Some("http://localhost/external.pac".into()),
        };
        state.bypass = vec!["external.local".into()];
    }
    assert_eq!(proxy.disable(&services).unwrap().services, original);
}

#[test]
fn normal_disable_handles_empty_original_endpoints_without_rewriting_addresses() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    for state in &mut proxy.runner.services {
        for protocol in [&mut state.web, &mut state.secure_web, &mut state.socks] {
            protocol.endpoint = ProxyEndpoint {
                host: String::new(),
                port: 0,
            };
        }
    }
    proxy.configure(&services, &target).unwrap();
    proxy.runner.calls.clear();
    assert!(!proxy.disable(&services).unwrap().unified_enabled());
    assert!(
        proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[0].starts_with("-set"))
            .all(|c| c[0].ends_with("state"))
    );
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn two_services_use_eight_writes_without_helper_and_restore_disabled_ports() {
    let (_dir, mut proxy, services, target) = fixture(7890, false);
    let services = &services[..2];
    for service in &mut proxy.runner.services {
        service.bypass = vec!["*.local".into()];
    }
    let original = proxy.runner.services.clone();
    assert!(target.matches(&proxy.configure(services, &target).unwrap()));
    assert_eq!(proxy.runner.writes, 8);
    assert!(!proxy.runner.calls.iter().any(|c| c[0].ends_with("state")));
    proxy.runner.writes = 0;
    proxy.disable(services).unwrap();
    assert_eq!(proxy.runner.writes, 14);
    assert_eq!(proxy.runner.services, original);
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn failure_during_address_or_bypass_write_restores_both_services() {
    for fail in 1..=8 {
        let (_dir, mut proxy, services, target) = fixture(7890, false);
        for state in &mut proxy.runner.services {
            state.bypass.clear();
        }
        let original = proxy.runner.services.clone();
        proxy.runner.fail_write = Some(fail);
        let err = proxy.configure(&services[..2], &target).unwrap_err();
        assert!(err.message.contains("injected write failure"));
        assert_eq!(proxy.runner.services, original);
        assert!(!proxy.recovery_path.exists());
    }
}

#[test]
fn new_pac_url_enables_once_per_service_and_restores_saved_disabled_url() {
    let (_dir, mut proxy, services, _) = fixture(7890, false);
    for service in &mut proxy.runner.services {
        service.auto_proxy.url = Some("http://localhost/old.pac".into());
    }
    let original = proxy.runner.services.clone();
    let target = SystemProxyTarget::Pac {
        url: "http://localhost/new.pac".into(),
    };
    assert!(target.matches(&proxy.configure(&services, &target).unwrap()));
    assert_eq!(proxy.runner.writes, services.len());
    assert_eq!(proxy.disable(&services).unwrap().services, original);
}

#[test]
fn changed_endpoints_are_written_and_pac_is_disabled_first() {
    let (_dir, mut proxy, services, target) = fixture(8080, false);
    for service in &mut proxy.runner.services {
        service.auto_proxy.enabled = true;
        service.auto_proxy.url = Some("http://localhost/old.pac".into());
    }
    let actual = proxy.configure(&services, &target).unwrap();
    assert!(target.matches(&actual));
    assert_eq!(proxy.runner.calls.len(), 56);
    for service in services {
        let writes: Vec<_> = proxy
            .runner
            .calls
            .iter()
            .filter(|c| c[0].starts_with("-set") && c[1] == service)
            .collect();
        assert_eq!(writes[0][0], "-setautoproxystate");
        assert_eq!(writes[0][2], "off");
    }
}

#[test]
fn cached_pac_url_only_needs_its_switch_and_repeated_enable_has_no_writes() {
    let (_dir, mut proxy, services, _) = fixture(7897, false);
    let url = "http://localhost/proxy.pac";
    for service in &mut proxy.runner.services {
        service.auto_proxy.url = Some(url.into());
    }
    let target = SystemProxyTarget::Pac { url: url.into() };
    assert!(target.matches(&proxy.configure(&services, &target).unwrap()));
    assert_eq!(proxy.runner.calls.len(), 44);
    assert_eq!(proxy.runner.writes, 4);
    proxy.runner.calls.clear();
    proxy.runner.writes = 0;
    assert!(target.matches(&proxy.configure(&services, &target).unwrap()));
    assert_eq!(proxy.runner.calls.len(), 40);
    assert_eq!(proxy.runner.writes, 0);
}

#[test]
fn ignored_switch_write_is_detected_and_original_state_is_restored() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    proxy.runner.ignore_writes = true;
    assert!(
        proxy
            .configure(&services, &target)
            .unwrap_err()
            .message
            .contains("did not match")
    );
    assert_eq!(proxy.runner.services, original);
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn every_delta_write_failure_rolls_back_all_services() {
    for fail in 1..=12 {
        let (_dir, mut proxy, services, target) = fixture(7897, false);
        let original = proxy.runner.services.clone();
        proxy.runner.fail_write = Some(fail);
        assert!(proxy.configure(&services, &target).is_err());
        assert_eq!(proxy.runner.services, original);
        assert!(!proxy.recovery_path.exists());
    }
}

#[test]
fn settings_save_rollback_uses_current_snapshot_not_original_recovery() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    proxy.configure(&services, &target).unwrap();
    let original_record = fs::read(&proxy.recovery_path).unwrap();
    let current = proxy.runner.services.clone();
    let next = SystemProxyTarget::Pac {
        url: "http://localhost/next.pac".into(),
    };
    let (previous, actual) = proxy.configure_with_snapshot(&services, &next).unwrap();
    assert_eq!(previous.services, current);
    assert!(next.matches(&actual));
    proxy.restore_snapshot(&previous).unwrap();
    assert_eq!(proxy.runner.services, current);
    assert_eq!(fs::read(&proxy.recovery_path).unwrap(), original_record);
    assert!(target.matches(&proxy.state(&services).unwrap()));
}

#[test]
fn external_disable_verifies_switches_without_a_second_post_read() {
    let (_dir, mut proxy, services, _) = fixture(7897, true);
    let actual = proxy.disable(&services).unwrap();
    assert!(!actual.unified_enabled());
    assert_eq!(proxy.runner.calls.len(), 52);
    assert!(!proxy.recovery_path.exists());

    let (_dir, mut proxy, services, _) = fixture(7897, true);
    proxy.runner.ignore_writes = true;
    assert!(
        proxy
            .disable(&services)
            .unwrap_err()
            .message
            .contains("remained enabled")
    );
    assert!(proxy.runner.services.iter().all(|s| s.web.enabled));
}

#[test]
fn helper_reply_timeout_preserves_recovery_without_fallback_or_rollback() {
    use std::{os::unix::net::UnixListener, time::Duration};
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let path = std::env::temp_dir().join(format!("v-timeout-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    proxy = proxy.with_helper(&path);
    let client = proxy.helper.as_mut().unwrap();
    assert!(client.timeout > verge_helper_protocol::SYSTEM_PROXY_LOCK_BUDGET);
    client.timeout = Duration::from_millis(60);

    // Leave the request in the socket queue so there is no reply by the deadline.
    let error = proxy.configure(&services[..1], &target).unwrap_err();
    assert_eq!(error.code, ErrorCode::RequestTimeout);
    assert_eq!(proxy.runner.writes, 0);
    assert!(proxy.recovery_pending());
    let record = fs::read(&proxy.recovery_path).unwrap();
    let _first = listener.accept().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );

    // Simulate the late commit. A subsequent restore can time out in the same way.
    let current = &mut proxy.runner.services[0];
    current.web.enabled = true;
    current.secure_web.enabled = true;
    current.socks.enabled = true;
    let error = proxy.disable(&services[..1]).unwrap_err();
    assert_eq!(error.code, ErrorCode::RequestTimeout);
    assert_eq!(fs::read(&proxy.recovery_path).unwrap(), record);
    assert_eq!(proxy.runner.writes, 0);
    let _second = listener.accept().unwrap();
    fs::remove_file(&path).unwrap();

    // A missing socket is safe to fall back from, including on recovery.
    let patches = [service_patch(&proxy.runner.services[0])];
    assert!(matches!(
        proxy.try_helper_apply(&patches).unwrap(),
        ProxyWrite::Networksetup("not_installed")
    ));
    assert!(!proxy.disable(&services[..1]).unwrap().unified_enabled());
    assert_eq!(proxy.runner.writes, 3);
    assert!(!proxy.recovery_pending());
}

#[test]
fn explicit_helper_lock_timeout_allows_verified_networksetup_fallback() {
    use std::os::unix::net::UnixListener;
    let (_dir, proxy, services, target) = fixture(7897, false);
    let path = std::env::temp_dir().join(format!("v-busy-{}.sock", std::process::id()));
    let listener = UnixListener::bind(&path).unwrap();
    let mut proxy = proxy.with_helper(&path);
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(matches!(
            serde_json::from_str::<HelperRequest>(&line).unwrap(),
            HelperRequest::ApplySystemProxy { .. }
        ));
        let response = HelperResponse::Error {
            code: "request_timeout".into(),
            message: "test lock unavailable".into(),
        };
        serde_json::to_writer(&mut stream, &response).unwrap();
        stream.write_all(b"\n").unwrap();
    });
    let state = proxy.configure(&services[..1], &target).unwrap();
    server.join().unwrap();
    fs::remove_file(&path).unwrap();
    assert!(target.matches(&state));
    assert_eq!(proxy.runner.writes, 3);
    assert!(proxy.recovery_pending());
}

#[test]
fn helper_fast_path_replaces_all_networksetup_writes_with_single_ipc_batch() {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        sync::{Arc, Mutex},
    };
    let (dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    let socket_path = std::env::temp_dir().join(format!(
        "verge-helper-fast-{}.sock",
        std::process::id()
    ));
    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).unwrap();
    let applied: Arc<Mutex<Vec<Vec<SystemProxyServicePatch>>>> = Arc::new(Mutex::new(Vec::new()));
    let shared_services: Arc<Mutex<Vec<SystemProxyServiceState>>> =
        Arc::new(Mutex::new(proxy.runner.services.clone()));
    let server_applied = applied.clone();
    let server_services = shared_services.clone();
    let server = std::thread::spawn(move || {
        for mut stream in listener.incoming().take(2).flatten() {
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: HelperRequest = serde_json::from_str(&line).unwrap();
            let HelperRequest::ApplySystemProxy { services: patches } = request else {
                panic!("unexpected helper request: {request:?}");
            };
            server_applied.lock().unwrap().push(patches.clone());
            let mut current = server_services.lock().unwrap();
            for patch in patches {
                let state = current
                    .iter_mut()
                    .find(|s| s.service == patch.service)
                    .unwrap();
                state.web = ProxyProtocolState {
                    enabled: patch.web.enabled,
                    endpoint: ProxyEndpoint {
                        host: patch.web.host,
                        port: patch.web.port,
                    },
                };
                state.secure_web = ProxyProtocolState {
                    enabled: patch.secure_web.enabled,
                    endpoint: ProxyEndpoint {
                        host: patch.secure_web.host,
                        port: patch.secure_web.port,
                    },
                };
                state.socks = ProxyProtocolState {
                    enabled: patch.socks.enabled,
                    endpoint: ProxyEndpoint {
                        host: patch.socks.host,
                        port: patch.socks.port,
                    },
                };
                state.auto_proxy = AutoProxyState {
                    enabled: patch.auto_proxy_enabled,
                    url: patch.auto_proxy_url,
                };
                state.bypass = patch.bypass;
            }
            serde_json::to_writer(&mut stream, &HelperResponse::SystemProxyApplied).unwrap();
            stream.write_all(b"\n").unwrap();
        }
    });

    struct SharedNetwork {
        services: Arc<Mutex<Vec<SystemProxyServiceState>>>,
        writes: usize,
    }
    impl sysproxy::macos::CommandRunner for SharedNetwork {
        fn run(&mut self, args: &[&str]) -> io::Result<std::process::Output> {
            if args[0].starts_with("-set") {
                self.writes += 1;
            }
            let mut sim = SimulatedNetwork {
                services: self.services.lock().unwrap().clone(),
                calls: Vec::new(),
                ignore_writes: false,
                fail_write: None,
                writes: 0,
            };
            let out = sim.run(args)?;
            *self.services.lock().unwrap() = sim.services;
            Ok(out)
        }
    }

    let mut fast_proxy = MacSystemProxy::new(
        SharedNetwork {
            services: shared_services.clone(),
            writes: 0,
        },
        dir.0.join("fast-recovery.json"),
    )
    .with_helper(&socket_path);

    let enabled = fast_proxy.configure(&services, &target).unwrap();
    assert!(target.matches(&enabled));
    assert_eq!(
        fast_proxy.runner.writes, 0,
        "helper fast path should bypass all networksetup writes"
    );
    let disabled = fast_proxy.disable(&services).unwrap();
    assert_eq!(disabled.services, original);
    assert_eq!(fast_proxy.runner.writes, 0);
    server.join().unwrap();
    let batches = applied.lock().unwrap();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].len(), 4);
    assert_eq!(batches[1].len(), 4);
    let _ = fs::remove_file(&socket_path);
    let _ = &mut proxy;
}

#[test]
fn expanding_managed_services_merges_new_service_into_existing_recovery_record() {
    let (_dir, mut proxy, services, target) = fixture(7897, false);
    let original = proxy.runner.services.clone();
    proxy.configure(&services[..1], &target).unwrap();
    assert_eq!(read_recovery(&proxy.recovery_path).unwrap().services.len(), 1);
    proxy.configure(&services[..2], &target).unwrap();
    assert_eq!(read_recovery(&proxy.recovery_path).unwrap().services.len(), 2);
    let restored = proxy.disable(&services[..2]).unwrap();
    assert_eq!(restored.services, original[..2]);
    assert!(!proxy.recovery_path.exists());
}

#[test]
fn proxy_log_sink_forwards_batch_and_fallback_details_without_network_values() {
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let (_dir, proxy, _, _) = fixture(7897, false);
    let mut proxy = proxy.with_log_sender(tx);
    proxy.native_snapshot = true;
    let start = std::time::Instant::now();
    proxy.log_proxy_phase("snapshot", start);
    proxy.log_proxy_write("write", start, ProxyWrite::Helper, true);
    proxy.log_proxy_write(
        "restore_write",
        start,
        ProxyWrite::Networksetup("not_installed"),
        true,
    );
    proxy.log_proxy_write("write", start, ProxyWrite::Helper, false);
    let logs: Vec<_> = rx.try_iter().collect();
    assert_eq!(logs.len(), 4);
    assert!(logs.iter().all(|l| l.source == crate::domain::LogSource::App && l.payload.contains("elapsed_ms=")));
    assert!(logs[1].payload.contains("backend=helper"));
    assert!(
        logs[2]
            .payload
            .contains("backend=networksetup, reason=not_installed")
    );
    assert_eq!(logs[3].level, "error");
    assert!(logs[3].payload.contains("reason=reply_timeout"));
}
