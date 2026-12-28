use super::*;
use crate::{
    domain::{ProxyDetails, ProxyGroup, ProxySnapshot, RunMode},
    mihomo::{ControllerRequest, ControllerResponse, ControllerTransport, MihomoClient},
};
use std::{
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64},
    },
    time::{Duration, Instant},
};

fn proxies() -> ProxySnapshot {
    ProxySnapshot {
        groups: vec![ProxyGroup {
            name: "group".into(),
            kind: "Selector".into(),
            selected: Some("a".into()),
            members: vec!["a".into(), "b".into(), "c".into(), "DIRECT".into()],
        }],
        proxies: ["a", "b", "c", "DIRECT"]
            .into_iter()
            .map(|name| {
                (
                    name.into(),
                    ProxyDetails {
                        kind: if name == "DIRECT" {
                            "Direct"
                        } else {
                            "Shadowsocks"
                        }
                        .into(),
                        ..Default::default()
                    },
                )
            })
            .collect(),
    }
}

fn baseline(proxies: &ProxySnapshot, mode: RunMode) -> Result<String, AppError> {
    Ok(format!("{:?}:{mode:?}", proxies.groups))
}

fn pending() -> checks::Pending {
    checks::Pending {
        plan: Plan {
            id: "opaque".into(),
            group: "group".into(),
            previous: "a".into(),
            proposed: "b".into(),
            expires_at: now() + 120,
        },
        baseline: baseline(&proxies(), RunMode::Rule).unwrap(),
        created: Instant::now(),
    }
}

#[derive(Default)]
struct FakeState {
    selected: String,
    writes: Vec<String>,
    probes: usize,
    fail_probe: bool,
    ignore_write: bool,
    lost_write_response: bool,
    external_change: bool,
}

struct Fake(Arc<Mutex<FakeState>>);
impl ControllerTransport for Fake {
    fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError> {
        let mut state = self.0.lock().unwrap();
        let mut status = 200;
        let body = match (request.method, request.path.as_str()) {
            ("GET", "/configs") => serde_json::json!({"mode":"rule"}),
            ("GET", "/proxies") => {
                if state.external_change && state.probes > 0 {
                    state.selected = "c".into();
                }
                serde_json::json!({"proxies":{
                    "group":{"type":"Selector","now":state.selected,"all":["a","b","c","DIRECT"]},
                    "a":{"type":"Shadowsocks"},"b":{"type":"Shadowsocks"},"c":{"type":"Shadowsocks"},"DIRECT":{"type":"Direct"}
                }})
            }
            ("PUT", "/proxies/group") => {
                let node = serde_json::from_str::<serde_json::Value>(&request.body.unwrap())
                    .unwrap()["name"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                state.writes.push(node.clone());
                if !state.ignore_write {
                    state.selected = node;
                }
                if state.lost_write_response {
                    return Err(error("lost response"));
                }
                status = 204;
                serde_json::Value::Null
            }
            ("GET", path) if path.contains("/delay?") => {
                state.probes += 1;
                if state.fail_probe {
                    return Err(error("timeout"));
                }
                serde_json::json!({"delay":20})
            }
            _ => panic!("unexpected request: {request:?}"),
        };
        Ok(ControllerResponse {
            status,
            body: body.to_string(),
        })
    }
}

fn client(state: FakeState) -> (MihomoClient<Fake>, Arc<Mutex<FakeState>>) {
    let state = Arc::new(Mutex::new(FakeState {
        selected: "a".into(),
        ..state
    }));
    (MihomoClient::new(Fake(state.clone())), state)
}

struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Self {
        let mut id = [0; 8];
        getrandom::fill(&mut id).unwrap();
        #[cfg(unix)]
        let root = std::path::PathBuf::from("/tmp");
        #[cfg(not(unix))]
        let root = std::env::temp_dir();
        let path = root.join(format!("verge-optimization-{}", hex::encode(id)));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn context(&self) -> Context {
        Context {
            socket: self.0.join("missing.sock"),
            controller: None,
            data_dir: self.0.clone(),
            profiles: crate::config::FileProfileStore::open(self.0.clone()).unwrap(),
            services: Vec::new(),
            recovery: self.0.join("recovery.json"),
            target: None,
            helper_socket: self.0.join("helper.sock"),
            tun_connected: false,
            errors: None,
            connections: None,
            epoch: Arc::new(AtomicU64::new(0)),
            active_probes: false,
            sample_cursor: 0,
        }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn audit_runtime_yaml_detects_conflicts_and_optimization_hints() {
    let clean: serde_yaml::Value = serde_yaml::from_str(
        "mixed-port: 7890\ntcp-concurrent: true\ndns:\n  enable: true\n  enhanced-mode: fake-ip\nrules:\n  - DOMAIN-SUFFIX,example.com,DIRECT\n",
    )
    .unwrap();
    assert_eq!(
        checks::audit_runtime_yaml(&clean, true),
        (Severity::Pass, "clean".into())
    );

    let tun_only_no_mixed: serde_yaml::Value =
        serde_yaml::from_str("mixed-port: 0\ntcp-concurrent: true\ntun:\n  enable: true\n")
            .unwrap();
    assert_eq!(
        checks::audit_runtime_yaml(&tun_only_no_mixed, false),
        (Severity::Pass, "clean".into())
    );
    let (sev, detail) = checks::audit_runtime_yaml(&tun_only_no_mixed, true);
    assert_eq!(sev, Severity::Warning);
    assert!(detail.contains("mixed-port=0"));

    let separate_port_no_mixed: serde_yaml::Value =
        serde_yaml::from_str("mixed-port: 0\nport: 7891\ntcp-concurrent: true\n").unwrap();
    assert_eq!(
        checks::audit_runtime_yaml(&separate_port_no_mixed, false),
        (Severity::Pass, "clean".into())
    );

    let hints: serde_yaml::Value = serde_yaml::from_str(
        "mixed-port: 7890\nrules:\n  - PROCESS-NAME,curl,DIRECT\n  - PROCESS-PATH,/usr/bin/ssh,DIRECT\n",
    )
    .unwrap();
    let (sev, detail) = checks::audit_runtime_yaml(&hints, false);
    assert_eq!(sev, Severity::Notice);
    assert!(detail.contains("tcp-concurrent=off"));
    assert!(detail.contains("process-rules=2"));

    let conflict: serde_yaml::Value = serde_yaml::from_str(
        "mixed-port: 0\ntcp-concurrent: true\ndns:\n  enable: false\n  enhanced-mode: fake-ip\n",
    )
    .unwrap();
    let (sev, detail) = checks::audit_runtime_yaml(&conflict, false);
    assert_eq!(sev, Severity::Warning);
    assert!(detail.contains("fake-ip-without-dns"));
    assert!(detail.contains("mixed-port=0"));
}

#[test]
fn local_summary_uses_latest_probes_and_requires_positive_local_evidence() {
    let unknown_report = Report {
        id: 6,
        findings: vec![
            Finding {
                code: "profile".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "core".into(),
                severity: Severity::Pass,
                detail: String::new(),
            },
            Finding {
                code: "system_proxy".into(),
                severity: Severity::Unknown,
                detail: String::new(),
            },
        ],
        ..Default::default()
    };
    let unknown_summary = summarize_local(&unknown_report).unwrap();
    assert!(!unknown_summary.all_local_passed);
    assert!(unknown_summary.has_unknown_local);

    let report = Report {
        id: 7,
        findings: vec![
            Finding {
                code: "config_audit".into(),
                severity: Severity::Notice,
                detail: "tcp-concurrent=off".into(),
            },
            Finding {
                code: "logs".into(),
                severity: Severity::Warning,
                detail: "3".into(),
            },
        ],
        measurements: vec![
            Measurement {
                node: "secret-node".into(),
                target: 0,
                delay_ms: Some(42),
                captured_at: 1,
            },
            Measurement {
                node: "secret-node".into(),
                target: 1,
                delay_ms: Some(55),
                captured_at: 1,
            },
            // Post-apply verification supersedes earlier passing measurement on target 1.
            Measurement {
                node: "secret-node".into(),
                target: 1,
                delay_ms: None,
                captured_at: 2,
            },
        ],
        groups: vec!["private-group".into()],
        ..Default::default()
    };
    let summary = summarize_local(&report).unwrap();
    let json = serde_json::to_string(&summary).unwrap();
    for private in ["secret-node", "private-group"] {
        assert!(!json.contains(private));
    }
    assert!(summary.issues.contains(&LocalIssue::ConfigAudit {
        detail: "tcp-concurrent=off".into()
    }));
    assert!(
        summary
            .issues
            .contains(&LocalIssue::RecentErrors { count: "3".into() })
    );
    assert_eq!(
        summary.probes,
        Some(ProbeSummary {
            passed: 1,
            failed: 1,
            min_ms: Some(42),
            max_ms: Some(42),
        })
    );
}

#[test]
fn health_requires_both_targets_on_the_same_node() {
    let mut report = Report::default();
    assert!(!checks::healthy(&report, "a"));
    report.measurements.push(Measurement {
        node: "a".into(),
        target: 0,
        delay_ms: Some(10),
        captured_at: 1,
    });
    report.measurements.push(Measurement {
        node: "b".into(),
        target: 1,
        delay_ms: Some(10),
        captured_at: 1,
    });
    assert!(!checks::healthy(&report, "a"));
    report.measurements.push(Measurement {
        node: "a".into(),
        target: 1,
        delay_ms: Some(10),
        captured_at: 1,
    });
    assert!(checks::healthy(&report, "a"));
}

#[test]
fn traversal_rejects_cycles_direct_and_nested_switches() {
    let mut snapshot = proxies();
    assert_eq!(checks::leaf(&snapshot, "group"), Some("a".into()));
    assert!(!checks::eligible(&snapshot, "DIRECT"));
    assert!(checks::selected_group(&snapshot, "group").is_some());
    snapshot.groups[0].selected = Some("group".into());
    assert_eq!(checks::leaf(&snapshot, "group"), None);
    assert!(checks::selected_group(&snapshot, "group").is_none());
    snapshot.groups[0].selected = Some("missing".into());
    assert_eq!(checks::leaf(&snapshot, "group"), None);
}

#[test]
fn optimization_excludes_tailnet_only_tailscale_and_keeps_exit_node_tailscale() {
    let mut snapshot = ProxySnapshot {
        groups: vec![ProxyGroup {
            name: "GLOBAL".into(),
            kind: "Selector".into(),
            selected: Some(crate::domain::TAILSCALE_PROXY.into()),
            members: vec![
                crate::domain::TAILSCALE_PROXY.into(),
                "Custom-Exit".into(),
                "NodeA".into(),
            ],
        }],
        ..Default::default()
    };
    snapshot.proxies.insert(
        crate::domain::TAILSCALE_PROXY.into(),
        ProxyDetails {
            kind: "Tailscale".into(),
            tailscale_exit_node: Some(false),
            ..Default::default()
        },
    );
    snapshot.proxies.insert(
        "Custom-Exit".into(),
        ProxyDetails {
            kind: "Tailscale".into(),
            tailscale_exit_node: Some(true),
            ..Default::default()
        },
    );
    snapshot.proxies.insert(
        "NodeA".into(),
        ProxyDetails {
            kind: "Shadowsocks".into(),
            ..Default::default()
        },
    );

    assert!(!checks::eligible(&snapshot, crate::domain::TAILSCALE_PROXY));
    assert_eq!(checks::leaf(&snapshot, "GLOBAL"), None);
    assert!(checks::selected_group(&snapshot, "GLOBAL").is_none());

    assert!(checks::eligible(&snapshot, "Custom-Exit"));
    snapshot.groups[0].selected = Some("Custom-Exit".into());
    assert_eq!(
        checks::leaf(&snapshot, "GLOBAL"),
        Some("Custom-Exit".into())
    );
    assert!(checks::selected_group(&snapshot, "GLOBAL").is_some());
}

#[test]
fn isolated_failure_is_not_a_switch_signal() {
    let mut report = Report::default();
    for target in 0..2 {
        report.measurements.push(Measurement {
            node: "a".into(),
            target,
            delay_ms: None,
            captured_at: 0,
        });
    }
    assert!(!checks::failed_twice(&report, "a"));
    report.measurements.extend(report.measurements.clone());
    assert!(checks::failed_twice(&report, "a"));
}

#[test]
fn apply_requires_durable_intent_and_verifies_both_targets() {
    let (mut client, state) = client(FakeState::default());
    let intent = Cell::new(false);
    let mut report = Report::default();
    checks::apply_verified(&mut client, &pending(), &mut report, baseline, || {
        assert!(state.lock().unwrap().writes.is_empty());
        intent.set(true);
        Ok(())
    })
    .unwrap();
    assert!(intent.get());
    assert_eq!(report.outcome.as_deref(), Some("optimization.applied"));
    assert_eq!(state.lock().unwrap().writes, ["b"]);
    assert_eq!(state.lock().unwrap().probes, 2);
}

#[test]
fn intent_failure_and_stale_or_expired_plans_never_write() {
    let (mut client, state) = client(FakeState::default());
    let mut report = Report::default();
    assert!(
        checks::apply_verified(&mut client, &pending(), &mut report, baseline, || Err(
            error("disk full")
        ))
        .is_err()
    );
    let mut stale = pending();
    stale.baseline = "old".into();
    assert!(
        checks::apply_verified(&mut client, &stale, &mut report, baseline, || panic!(
            "stale intent"
        ))
        .is_err()
    );
    let mut expired = pending();
    expired.created = Instant::now() - Duration::from_secs(121);
    assert!(
        checks::apply_verified(&mut client, &expired, &mut report, baseline, || panic!(
            "expired intent"
        ))
        .is_err()
    );
    assert!(state.lock().unwrap().writes.is_empty());
}

#[test]
fn failed_verification_rolls_back_even_if_write_responses_are_lost() {
    let (mut client, state) = client(FakeState {
        fail_probe: true,
        lost_write_response: true,
        ..Default::default()
    });
    let mut report = Report::default();
    checks::apply_verified(&mut client, &pending(), &mut report, baseline, || Ok(())).unwrap();
    assert_eq!(state.lock().unwrap().writes, ["b", "a"]);
    assert_eq!(report.outcome.as_deref(), Some("optimization.restored"));
}

#[test]
fn rollback_never_overwrites_an_external_selection() {
    let (mut client, state) = client(FakeState {
        fail_probe: true,
        external_change: true,
        ..Default::default()
    });
    assert!(
        checks::apply_verified(
            &mut client,
            &pending(),
            &mut Report::default(),
            baseline,
            || Ok(())
        )
        .is_err()
    );
    assert_eq!(state.lock().unwrap().writes, ["b"]);
    assert_eq!(state.lock().unwrap().selected, "c");
}

#[test]
fn rejected_write_does_not_claim_success_or_attempt_rollback() {
    let (mut client, state) = client(FakeState {
        ignore_write: true,
        ..Default::default()
    });
    let mut report = Report::default();
    checks::apply_verified(&mut client, &pending(), &mut report, baseline, || Ok(())).unwrap();
    assert_eq!(report.outcome.as_deref(), Some("optimization.not_applied"));
    assert_eq!(state.lock().unwrap().probes, 0);
}

#[test]
fn cancelled_and_deadline_limited_probes_do_not_send_requests() {
    let (mut client, state) = client(FakeState::default());
    let mut report = Report::default();
    checks::measure(
        &mut client,
        "a",
        &mut report,
        &AtomicBool::new(true),
        Instant::now() + Duration::from_secs(30),
    );
    assert!(report.partial);
    checks::measure(
        &mut client,
        "a",
        &mut report,
        &AtomicBool::new(false),
        Instant::now(),
    );
    assert_eq!(state.lock().unwrap().probes, 0);
}

#[test]
fn history_is_bounded_redacted_and_non_replayable() {
    let report = Report {
        captured_at: now(),
        groups: vec!["private-group".into()],
        plan: Some(pending().plan),
        explanation: Some("cloud answer".into()),
        measurements: vec![Measurement {
            node: "private-node".into(),
            target: 0,
            delay_ms: Some(10),
            captured_at: now(),
        }],
        ..Default::default()
    };
    let saved = service::persisted_history(&Snapshot {
        history: vec![report; 60],
        ..Default::default()
    });
    assert_eq!(saved.len(), 50);
    let directory = Scratch::new();
    let paths = crate::config::DataPaths::new(&directory.0);
    paths.ensure_private_runtime_dir().unwrap();
    std::fs::write(
        paths.doctor_history_file(),
        serde_json::to_vec(&serde_json::json!({"version": 1, "history": saved})).unwrap(),
    )
    .unwrap();
    assert_eq!(
        Service::new(directory.0.clone()).snapshot().history.len(),
        50
    );
    let json = serde_json::to_string(&saved).unwrap();
    for private in ["private-", "opaque", "cloud answer"] {
        assert!(!json.contains(private));
    }
    assert!(json.contains("node-1"));
}

#[test]
fn default_is_off_and_interrupted_intent_is_not_replayed() {
    let directory = Scratch::new();
    let mut service = Service::new(directory.0.clone());
    assert!(!service.snapshot().observe);
    service.observe(&crate::domain::RealtimeEvent::Log(
        crate::domain::LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "error".into(),
            payload: "private".into(),
        },
    ));
    assert_eq!(service.observations(), (None, None));
    assert!(
        service
            .handle(
                Command::Apply {
                    id: "invented".into()
                },
                directory.context()
            )
            .is_err()
    );
    let paths = crate::config::DataPaths::new(&directory.0);
    paths.ensure_private_runtime_dir().unwrap();
    std::fs::write(paths.optimization_intent_file(), "{}").unwrap();
    let mut restarted = Service::new(directory.0.clone());
    assert_eq!(
        restarted.snapshot().error.as_deref(),
        Some("optimization.apply_unknown")
    );
    restarted
        .handle(Command::ClearHistory, directory.context())
        .unwrap();
    assert!(!paths.optimization_intent_file().exists());
}

#[test]
fn daily_budget_survives_restart_and_clear() {
    let directory = Scratch::new();
    let paths = crate::config::DataPaths::new(&directory.0);
    std::fs::create_dir_all(paths.config_dir()).unwrap();
    paths.ensure_private_runtime_dir().unwrap();
    std::fs::write(
        paths.automation_file(),
        serde_json::json!({"version": 1, "observe_enabled": true}).to_string(),
    )
    .unwrap();
    std::fs::write(
        paths.doctor_history_file(),
        serde_json::json!({"version": 1, "day": now()/86400, "runs": 144}).to_string(),
    )
    .unwrap();
    let mut service = Service::new(directory.0.clone());
    service
        .handle(Command::ClearHistory, directory.context())
        .unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(paths.doctor_history_file()).unwrap()).unwrap();
    assert_eq!(saved["runs"], 144);
    assert!(service.snapshot().observe);
    assert!(
        service.snapshot().active_probes,
        "active probes are enabled by default unless explicitly disabled"
    );
}

#[test]
fn active_probe_consent_is_required_persisted_and_revocable() {
    let directory = Scratch::new();
    let mut service = Service::new(directory.0.clone());
    assert!(
        service.snapshot().active_probes,
        "active probes default to enabled for direct diagnostics"
    );
    // Even a caller-supplied Context cannot bypass the daemon-owned permission.
    let mut context = directory.context();
    context.active_probes = true;
    service
        .handle(Command::SetActiveProbes { enabled: false }, context.clone())
        .unwrap();
    assert!(!Service::new(directory.0.clone()).snapshot().active_probes);
    for command in [
        Command::Optimize {
            group: "group".into(),
        },
        Command::Apply { id: "fake".into() },
    ] {
        assert_eq!(
            service
                .handle(command, context.clone())
                .unwrap_err()
                .message,
            "optimization.probes_required"
        );
    }
    service
        .handle(Command::SetActiveProbes { enabled: true }, context.clone())
        .unwrap();
    let mut restarted = Service::new(directory.0.clone());
    assert!(restarted.snapshot().active_probes);
    restarted
        .handle(Command::ClearHistory, context.clone())
        .unwrap();
    assert!(restarted.snapshot().active_probes);
    restarted
        .handle(Command::SetActiveProbes { enabled: false }, context.clone())
        .unwrap();
    assert!(!Service::new(directory.0.clone()).snapshot().active_probes);
    assert!(
        checks::apply(
            &directory.context(),
            &pending(),
            &mut Report::default(),
            || panic!("no journal without consent")
        )
        .is_err()
    );
}

#[test]
fn bounded_sampling_rotates_and_handles_empty_or_changed_topology() {
    let nodes = ["a", "b", "c", "d", "e"].map(String::from);
    for cursor in 0..10 {
        assert_eq!(
            checks::sampled_nodes(&nodes, cursor, 1),
            vec![&nodes[cursor as usize % 5]]
        );
        let manual = checks::sampled_nodes(&nodes, cursor, 3);
        assert_eq!(manual.len(), 3);
        assert_eq!(manual[0], &nodes[cursor as usize % 5]);
    }
    assert!(checks::sampled_nodes(&[], u64::MAX, 1).is_empty());
    assert_eq!(
        checks::sampled_nodes(&nodes[..1], u64::MAX, 3),
        vec![&nodes[0]]
    );
    assert_eq!(
        checks::sampled_nodes(&nodes[..2], 4, 3),
        vec![&nodes[0], &nodes[1]]
    );
}

#[test]
#[cfg(unix)]
fn local_checks_never_send_delay_requests_without_consent_and_rotate_when_allowed() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixListener,
    };
    let directory = Scratch::new();
    let context = directory.context();
    let listener = UnixListener::bind(&context.socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let server = std::thread::spawn(move || {
        while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            // On macOS/BSD, accepted UnixStream inherits O_NONBLOCK from a non-blocking listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut byte = [0];
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut incomplete = false;
            while !bytes.ends_with(b"\r\n\r\n") {
                match stream.read_exact(&mut byte) {
                    Ok(()) => bytes.push(byte[0]),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        if stopped.load(std::sync::atomic::Ordering::Relaxed)
                            || Instant::now() >= deadline
                        {
                            incomplete = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                        incomplete = true;
                        break;
                    }
                    Err(error) => panic!("mock server read failed: {error}"),
                }
            }
            if incomplete {
                continue;
            }
            let text = String::from_utf8(bytes).unwrap();
            let path = text.split_whitespace().nth(1).unwrap();
            captured.lock().unwrap().push(path.to_owned());
            let body = match path {
                "/version" => serde_json::json!({"version":"test"}),
                "/configs" => serde_json::json!({"mode":"rule"}),
                "/proxies" => serde_json::json!({"proxies":{
                    "GroupA":{"type":"Selector","now":"a","all":["a","b"]},
                    "GroupB":{"type":"Selector","now":"b","all":["a","b"]},
                    "a":{"type":"Shadowsocks"}, "b":{"type":"Shadowsocks"}
                }}),
                _ if path.contains("/delay?") => serde_json::json!({"delay":20}),
                _ => panic!("unexpected request: {path}"),
            }
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    for background in [false, true] {
        let report = checks::check(
            &context,
            1,
            None,
            background,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
        .report;
        assert!(report.measurements.is_empty());
        assert!(report.findings.iter().any(|f| f.code == "probes_disabled"));
    }
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .all(|p| !p.contains("/delay?"))
    );
    let mut context = context;
    context.active_probes = true;
    for (cursor, node) in [(0, "a"), (1, "b"), (2, "a")] {
        context.sample_cursor = cursor;
        let report = checks::check(
            &context,
            cursor + 2,
            None,
            true,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
        .report;
        assert_eq!(report.measurements.len(), 2);
        assert!(report.measurements.iter().all(|m| m.node == node));
        assert!(report.partial);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    server.join().unwrap();
}

#[test]
fn warning_dial_failures_reach_observer_without_retaining_payloads() {
    let directory = Scratch::new();
    let mut service = Service::new(directory.0.clone());
    service
        .handle(Command::Configure { observe: true }, directory.context())
        .unwrap();
    for (level, payload) in [
        (
            "warning",
            "[TCP] dial Proxy (match Match/) 127.0.0.1:1 --> private.test:443 error: connect: connection refused",
        ),
        (
            "warn",
            "[UDP] dial Proxy 127.0.0.1:2 --> private.test:53 error: dns resolve failed",
        ),
        ("ERROR", "core failure"),
        ("warning", "configuration uses a deprecated field"),
        ("info", "[TCP] dial Proxy error: not a failure-level event"),
    ] {
        service.observe(&crate::domain::RealtimeEvent::Log(
            crate::domain::LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: level.into(),
                payload: payload.into(),
            },
        ));
    }
    assert_eq!(service.observations().0, Some(3));
    let paths = crate::config::DataPaths::new(&directory.0);
    let saved = std::fs::read_to_string(paths.automation_file()).unwrap();
    assert!(!saved.contains("private.test"));
    assert!(!paths.doctor_history_file().exists());
    service
        .handle(Command::Configure { observe: false }, directory.context())
        .unwrap();
    assert_eq!(service.observations().0, None);
}

#[test]
fn local_check_with_no_core_finishes_without_any_model() {
    let directory = Scratch::new();
    let result = checks::check(
        &directory.context(),
        1,
        None,
        false,
        &AtomicBool::new(false),
        |_| {},
    );
    #[cfg(unix)]
    {
        let result = result.unwrap();
        assert!(result.report.partial);
        assert!(
            result
                .report
                .findings
                .iter()
                .any(|f| f.code == "core" && f.severity == Severity::Warning)
        );
        assert!(result.pending.is_none());
    }
    #[cfg(not(unix))]
    {
        let Err(err) = result else {
            panic!("expected optimization.core_unavailable on non-unix targets");
        };
        assert_eq!(err.code, ErrorCode::Conflict);
        assert_eq!(err.message, "optimization.core_unavailable");
    }
}

#[test]
fn configuration_or_network_change_during_confirmation_prevents_write() {
    let (mut client, state) = client(FakeState::default());
    let calls = Cell::new(0);
    let result = checks::apply_verified(
        &mut client,
        &pending(),
        &mut Report::default(),
        |proxies, mode| {
            calls.set(calls.get() + 1);
            if calls.get() >= 2 {
                Ok("changed-network".into())
            } else {
                baseline(proxies, mode)
            }
        },
        || panic!("must not journal a stale plan"),
    );
    assert!(result.is_err());
    assert!(state.lock().unwrap().writes.is_empty());
}

fn pinned_mihomo_controller_yaml(
    use_unix_socket: bool,
    socket: &std::path::Path,
    controller: std::net::SocketAddr,
    secret: &str,
) -> String {
    if use_unix_socket {
        format!("external-controller-unix: {}\n", socket.display())
    } else {
        format!("external-controller: {controller}\nsecret: {secret}\n")
    }
}

fn start_pinned_mihomo_fixture(
    active_probes: bool,
    body_yaml: impl FnOnce(u16) -> String,
) -> (Scratch, Context, crate::mihomo::CoreSupervisor) {
    use crate::mihomo::{CoreSupervisor, MihomoConfig, SidecarManifest};

    let binary = std::path::PathBuf::from(std::env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN"));
    SidecarManifest::load(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/mihomo/manifest.json"),
    )
    .unwrap()
    .target(crate::daemon::sidecar_target().unwrap())
    .unwrap()
    .verify_executable(&binary)
    .unwrap();

    let directory = Scratch::new();
    let mut context = directory.context();
    context.active_probes = active_probes;

    let controller_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let controller = controller_listener.local_addr().unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop((controller_listener, dead_listener));

    let secret = "isolated-contract-secret";
    #[cfg(unix)]
    {
        context.socket = directory.0.join("core.sock");
    }
    #[cfg(not(unix))]
    {
        context.controller = Some((controller, secret.into()));
    }

    let config_path = directory.0.join("test.yaml");
    let config_yaml = format!(
        "{}{}",
        pinned_mihomo_controller_yaml(cfg!(unix), &context.socket, controller, secret),
        body_yaml(dead_port),
    );
    std::fs::write(&config_path, config_yaml).unwrap();

    let mut core = CoreSupervisor::new(
        MihomoConfig {
            binary,
            working_dir: directory.0.clone(),
            controller,
            secret: secret.into(),
            max_restarts: 0,
            restart_backoff: Duration::from_millis(20),
            stop_timeout: Duration::from_secs(2),
            log_capacity: 20,
        },
        config_path,
    )
    .unwrap();
    #[cfg(unix)]
    core.set_internal_socket(context.socket.clone());
    core.start().unwrap();
    let ready = Instant::now() + Duration::from_secs(5);
    while core.health(Duration::from_millis(100)).is_err() {
        assert!(Instant::now() < ready, "{:?}", core.logs());
        std::thread::sleep(Duration::from_millis(20));
    }
    (directory, context, core)
}

#[test]
fn pinned_mihomo_fixture_uses_current_target_and_platform_controller_yaml() {
    use crate::mihomo::SidecarManifest;

    let manifest = SidecarManifest::load(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/mihomo/manifest.json"),
    )
    .unwrap();
    assert!(
        manifest
            .target(crate::daemon::sidecar_target().unwrap())
            .is_ok(),
        "manifest must contain current build target {}",
        crate::daemon::sidecar_target().unwrap()
    );

    let socket = std::path::Path::new("/tmp/verge-core.sock");
    let addr: std::net::SocketAddr = "127.0.0.1:19090".parse().unwrap();
    let unix_yaml = pinned_mihomo_controller_yaml(true, socket, addr, "test-secret");
    assert_eq!(
        unix_yaml,
        "external-controller-unix: /tmp/verge-core.sock\n"
    );
    assert!(!unix_yaml.contains("external-controller:"));

    let tcp_yaml = pinned_mihomo_controller_yaml(false, socket, addr, "test-secret");
    assert_eq!(
        tcp_yaml,
        "external-controller: 127.0.0.1:19090\nsecret: test-secret\n"
    );
    assert!(!tcp_yaml.contains("external-controller-unix:"));
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn optimization_failed_probe_restores_selection_on_pinned_mihomo() {
    let (_directory, context, mut core) = start_pinned_mihomo_fixture(true, |dead_port| {
        format!(
            "mode: rule\nlog-level: silent\ndns:\n  enable: false\nproxies:\n- {{name: a, type: http, server: 127.0.0.1, port: {dead_port}}}\n- {{name: b, type: http, server: 127.0.0.1, port: {dead_port}}}\nproxy-groups:\n- name: group\n  type: select\n  proxies: [a, b]\nrules: ['MATCH,group']\n"
        )
    });
    let mut client = context.client().unwrap();
    let snapshot = client.proxy_groups().unwrap();
    let mut pending = pending();
    pending.baseline = context.baseline(&snapshot, client.mode().unwrap()).unwrap();
    let mut report = Report::default();
    checks::apply(&context, &pending, &mut report, || Ok(())).unwrap();
    assert_eq!(report.outcome.as_deref(), Some("optimization.restored"));
    assert_eq!(report.measurements.len(), 2);
    assert!(
        client
            .proxy_groups()
            .unwrap()
            .groups
            .iter()
            .any(|g| g.name == "group" && g.selected.as_deref() == Some("a"))
    );
    core.stop().unwrap();
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn optimization_default_check_does_not_probe_or_change_fallback() {
    let (_directory, mut context, mut core) = start_pinned_mihomo_fixture(false, |dead_port| {
        format!(
            "mode: rule\nlog-level: silent\ndns:\n  enable: false\nproxies:\n- {{name: a, type: http, server: 127.0.0.1, port: {dead_port}}}\n- {{name: b, type: http, server: 127.0.0.1, port: {dead_port}}}\nproxy-groups:\n- name: AutoFallback\n  type: fallback\n  proxies: [a, b]\n  url: https://www.gstatic.com/generate_204\n  interval: 0\n  lazy: true\nrules: ['MATCH,AutoFallback']\n"
        )
    });

    let mut client = context.client().unwrap();
    let before = client.proxy_groups().unwrap();
    for background in [false, true] {
        let result = checks::check(
            &context,
            1,
            None,
            background,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(result.report.measurements.is_empty());
        assert!(
            result
                .report
                .findings
                .iter()
                .any(|f| f.code == "probes_disabled" && f.severity == Severity::Unknown)
        );
        let after = client.proxy_groups().unwrap();
        assert_eq!(before.groups, after.groups);
        assert_eq!(before.proxies["a"].delay, after.proxies["a"].delay);
        assert_eq!(before.proxies["b"].delay, after.proxies["b"].delay);
    }
    assert!(
        checks::check(
            &context,
            2,
            Some("group"),
            false,
            &AtomicBool::new(false),
            |_| {}
        )
        .is_err()
    );
    assert!(
        checks::apply(&context, &pending(), &mut Report::default(), || panic!(
            "no write"
        ))
        .is_err()
    );
    // Opt-in permits measurements; no assumption about the core's initial history
    // or independent health jobs is needed for the consent boundary.
    context.active_probes = true;
    let result = checks::check(&context, 3, None, true, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(result.report.measurements.len(), 2);
    assert!(result.report.measurements.iter().all(|m| m.node == "a"));
    let after = client.proxy_groups().unwrap();
    assert_eq!(after.proxies["a"].delay, Some(0));
    core.stop().unwrap();
}

#[test]
fn probe_permission_and_check_are_started_by_one_confirmed_command() {
    let directory = Scratch::new();
    let mut service = Service::new(directory.0.clone());
    assert!(service.snapshot().active_probes);
    service
        .handle(
            Command::SetActiveProbes { enabled: false },
            directory.context(),
        )
        .unwrap();
    assert!(!service.snapshot().active_probes);
    service
        .handle(Command::AllowProbesAndCheck, directory.context())
        .unwrap();
    assert!(service.snapshot().active_probes);
    let deadline = Instant::now() + Duration::from_secs(5);
    while service.snapshot().busy() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(service.snapshot().report.is_some());
    assert!(Service::new(directory.0.clone()).snapshot().active_probes);
}

#[test]
fn ordered_rule_targets_handles_logic_rules_sub_rules_and_direct_only() {
    let yaml: serde_yaml::Value = serde_yaml::from_str(
        r#"
rules:
  - DOMAIN-SUFFIX,openai.com,AI
  - IP-CIDR,192.168.0.0/16,DIRECT,no-resolve
  - AND,((DOMAIN,api.example.com),(DST-PORT,443)),Work
  - SUB-RULE,(NETWORK,tcp),tcp-block
  - MATCH,PROXY
sub-rules:
  tcp-block:
    - DOMAIN-KEYWORD,stream,Media
    - SUB-RULE,(NETWORK,tcp),tcp-block
"#,
    )
    .unwrap();
    let targets = checks::ordered_rule_targets(&yaml);
    assert_eq!(targets, vec!["PROXY", "AI", "DIRECT", "Work", "Media"]);

    let direct_only: serde_yaml::Value =
        serde_yaml::from_str("rules:\n  - MATCH,DIRECT\n").unwrap();
    assert_eq!(checks::ordered_rule_targets(&direct_only), vec!["DIRECT"]);
}

fn multi_group_snapshot(proxy_selected: &str) -> ProxySnapshot {
    let mut proxies = ProxySnapshot {
        groups: vec![
            ProxyGroup {
                name: "PROXY".into(),
                kind: "Selector".into(),
                selected: Some(proxy_selected.into()),
                members: vec!["HK01".into(), "Auto-Best".into(), "hy2".into()],
            },
            ProxyGroup {
                name: "Auto-Best".into(),
                kind: "URLTest".into(),
                selected: Some("HK01".into()),
                members: vec!["HK01".into(), "SG01".into()],
            },
            ProxyGroup {
                name: "AI".into(),
                kind: "Selector".into(),
                selected: Some("AIdead".into()),
                members: vec!["AIdead".into(), "AIbackup".into()],
            },
            ProxyGroup {
                name: "hy2".into(),
                kind: "Selector".into(),
                selected: Some("hy2dead".into()),
                members: vec!["hy2dead".into(), "hy2alt".into()],
            },
        ],
        proxies: std::collections::BTreeMap::new(),
    };
    for node in ["HK01", "SG01", "AIdead", "AIbackup", "hy2dead", "hy2alt"] {
        proxies.proxies.insert(
            node.into(),
            ProxyDetails {
                kind: "Shadowsocks".into(),
                ..Default::default()
            },
        );
    }
    proxies
}

#[test]
fn unused_unreachable_group_is_excluded_from_probes_and_auto_failover() {
    let proxies = multi_group_snapshot("HK01");
    let yaml: serde_yaml::Value = serde_yaml::from_str("rules:\n  - MATCH,PROXY\n").unwrap();
    let rule_targets = checks::ordered_rule_targets(&yaml);

    // Network Doctor probes only the active primary chain (HK01), never unused hy2 or AI.
    let nodes = checks::active_probe_nodes(&proxies, RunMode::Rule, Some(&yaml), &[]);
    assert_eq!(nodes, vec!["HK01"]);

    // Auto Smart Failover targets only PROXY, never unused hy2.
    let policy = FailoverPolicy {
        enabled: true,
        target_groups: Vec::new(),
        failure_threshold: 2,
        cooldown_secs: 300,
    };
    let preferred = vec!["PROXY".into(), "Auto-Best".into(), "hy2".into()];
    let targets = failover::resolve_target_groups(
        &proxies,
        RunMode::Rule,
        &policy,
        &preferred,
        Some(&rule_targets),
    );
    let target_names: Vec<&str> = targets.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(target_names, vec!["PROXY"]);

    // Even when PROXY delegates to a URLTest group (so PROXY itself is not a direct leaf selector),
    // Auto Smart Failover must NOT fall through to the unused hy2 group.
    let nested_proxies = multi_group_snapshot("Auto-Best");
    assert_eq!(
        checks::active_probe_nodes(&nested_proxies, RunMode::Rule, Some(&yaml), &[]),
        vec!["HK01"]
    );
    let nested_targets = failover::resolve_target_groups(
        &nested_proxies,
        RunMode::Rule,
        &policy,
        &preferred,
        Some(&rule_targets),
    );
    assert!(
        nested_targets.is_empty(),
        "URLTest-backed primary group must not fall through to unused hy2"
    );

    // Direct-only rules must also avoid probing or failing over unused hy2.
    let direct_yaml: serde_yaml::Value =
        serde_yaml::from_str("rules:\n  - MATCH,DIRECT\n").unwrap();
    let direct_targets = checks::ordered_rule_targets(&direct_yaml);
    assert!(
        checks::active_probe_nodes(&proxies, RunMode::Rule, Some(&direct_yaml), &[]).is_empty()
    );
    assert!(
        failover::resolve_target_groups(
            &proxies,
            RunMode::Rule,
            &policy,
            &preferred,
            Some(&direct_targets),
        )
        .is_empty()
    );
}

#[test]
fn active_primary_and_rule_referenced_groups_trigger_probes_and_failover() {
    let proxies = multi_group_snapshot("HK01");
    let yaml: serde_yaml::Value =
        serde_yaml::from_str("rules:\n  - DOMAIN-SUFFIX,openai.com,AI\n  - MATCH,PROXY\n").unwrap();
    let rule_targets = checks::ordered_rule_targets(&yaml);

    // Active primary (PROXY -> HK01) and rule-referenced (AI -> AIdead) are probed; unused hy2 is not.
    let nodes = checks::active_probe_nodes(&proxies, RunMode::Rule, Some(&yaml), &[]);
    assert_eq!(nodes, vec!["HK01", "AIdead"]);

    let policy = FailoverPolicy {
        enabled: true,
        target_groups: Vec::new(),
        failure_threshold: 2,
        cooldown_secs: 300,
    };
    let targets =
        failover::resolve_target_groups(&proxies, RunMode::Rule, &policy, &[], Some(&rule_targets));
    let target_names: Vec<&str> = targets.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(target_names, vec!["PROXY", "AI"]);

    // When PROXY itself selects hy2, hy2 is on the active primary chain and MUST be monitored.
    let chained_hy2 = multi_group_snapshot("hy2");
    let primary_only_yaml: serde_yaml::Value =
        serde_yaml::from_str("rules:\n  - MATCH,PROXY\n").unwrap();
    let primary_only_targets = checks::ordered_rule_targets(&primary_only_yaml);
    assert_eq!(
        checks::active_probe_nodes(&chained_hy2, RunMode::Rule, Some(&primary_only_yaml), &[]),
        vec!["hy2dead"]
    );
    let chained_targets = failover::resolve_target_groups(
        &chained_hy2,
        RunMode::Rule,
        &policy,
        &[],
        Some(&primary_only_targets),
    );
    assert_eq!(
        chained_targets
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>(),
        vec!["hy2"]
    );

    // Explicit failover_policy.target_groups opts a group into both probing and failover.
    let explicit = vec!["hy2".to_owned()];
    assert_eq!(
        checks::active_probe_nodes(&proxies, RunMode::Rule, Some(&primary_only_yaml), &explicit),
        vec!["HK01", "hy2dead"]
    );
    let explicit_policy = FailoverPolicy {
        enabled: true,
        target_groups: explicit,
        failure_threshold: 2,
        cooldown_secs: 300,
    };
    let explicit_targets = failover::resolve_target_groups(
        &proxies,
        RunMode::Rule,
        &explicit_policy,
        &[],
        Some(&primary_only_targets),
    );
    assert_eq!(
        explicit_targets
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>(),
        vec!["hy2"]
    );
}

#[test]
#[cfg(unix)]
fn check_ignores_unreachable_unused_hy2_and_flags_unreachable_rule_referenced_group() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixListener,
    };

    let directory = Scratch::new();
    let mut context = directory.context();
    context.active_probes = true;
    let listener = UnixListener::bind(&context.socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let captured = requests.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();

    let server = std::thread::spawn(move || {
        while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut byte = [0];
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut incomplete = false;
            while !bytes.ends_with(b"\r\n\r\n") {
                match stream.read_exact(&mut byte) {
                    Ok(()) => bytes.push(byte[0]),
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        if stopped.load(std::sync::atomic::Ordering::Relaxed)
                            || Instant::now() >= deadline
                        {
                            incomplete = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
                        incomplete = true;
                        break;
                    }
                    Err(err) => panic!("mock server read failed: {err}"),
                }
            }
            if incomplete {
                continue;
            }
            let text = String::from_utf8(bytes).unwrap();
            let path = text.split_whitespace().nth(1).unwrap();
            captured.lock().unwrap().push(path.to_owned());
            let (status, body) = match path {
                "/version" => ("200 OK", serde_json::json!({"version": "test"}).to_string()),
                "/configs" => ("200 OK", serde_json::json!({"mode": "rule"}).to_string()),
                "/proxies" => (
                    "200 OK",
                    serde_json::json!({"proxies": {
                        "PROXY": {"type": "Selector", "now": "HK01", "all": ["HK01", "hy2"]},
                        "AI": {"type": "Selector", "now": "AIdead", "all": ["AIdead", "AIbackup"]},
                        "hy2": {"type": "Selector", "now": "hy2dead", "all": ["hy2dead"]},
                        "HK01": {"type": "Shadowsocks"},
                        "AIdead": {"type": "Shadowsocks"},
                        "AIbackup": {"type": "Shadowsocks"},
                        "hy2dead": {"type": "Hysteria2"}
                    }})
                    .to_string(),
                ),
                _ if path.starts_with("/proxies/HK01/delay?") => {
                    ("200 OK", serde_json::json!({"delay": 35}).to_string())
                }
                _ if path.starts_with("/proxies/AIdead/delay?")
                    || path.starts_with("/proxies/hy2dead/delay?") =>
                {
                    ("504 Gateway Timeout", r#"{"message":"timeout"}"#.into())
                }
                _ => panic!("unexpected request: {path}"),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });

    // Case 1: Only MATCH,PROXY is active; hy2dead is unreferenced and MUST NOT fail the report.
    std::fs::write(
        {
            let p = crate::config::DataPaths::new(&directory.0).runtime_config_yaml();
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            p
        },
        "mode: rule\nrules:\n  - MATCH,PROXY\n",
    )
    .unwrap();
    let healthy_report = checks::check(&context, 10, None, false, &AtomicBool::new(false), |_| {})
        .unwrap()
        .report;
    let healthy_probes = summarize_local(&healthy_report)
        .and_then(|s| s.probes)
        .expect("HK01 should be probed");
    assert_eq!(healthy_probes.passed, 2);
    assert_eq!(healthy_probes.failed, 0);
    assert!(healthy_report.measurements.iter().all(|m| m.node == "HK01"));
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .all(|p| !p.contains("hy2dead")),
        "unused hy2dead must never be probed"
    );

    // Case 2: Adding a rule referencing AI makes AIdead active and MUST trigger failed probes.
    std::fs::write(
        {
            let p = crate::config::DataPaths::new(&directory.0).runtime_config_yaml();
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            p
        },
        "mode: rule\nrules:\n  - DOMAIN-SUFFIX,openai.com,AI\n  - MATCH,PROXY\n",
    )
    .unwrap();
    let abnormal_report = checks::check(&context, 11, None, false, &AtomicBool::new(false), |_| {})
        .unwrap()
        .report;
    let abnormal_probes = summarize_local(&abnormal_report)
        .and_then(|s| s.probes)
        .expect("active probes should be recorded");
    assert_eq!(abnormal_probes.passed, 2);
    assert_eq!(abnormal_probes.failed, 2);
    assert!(
        abnormal_report
            .measurements
            .iter()
            .any(|m| m.node == "AIdead" && m.delay_ms.is_none())
    );
    assert!(
        abnormal_report
            .measurements
            .iter()
            .all(|m| m.node != "hy2dead")
    );

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    server.join().unwrap();
}

#[test]
fn failover_cycle_switches_rule_referenced_group_and_ignores_unused_hy2() {
    struct MultiGroupTransport {
        ai_selected: Arc<Mutex<String>>,
        hy2_selected: Arc<Mutex<String>>,
        switches: Arc<Mutex<Vec<(String, String)>>>,
        probed: Arc<Mutex<Vec<String>>>,
    }

    impl ControllerTransport for MultiGroupTransport {
        fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError> {
            match (request.method, request.path.as_str()) {
                ("GET", "/configs") => Ok(ControllerResponse {
                    status: 200,
                    body: r#"{"mode":"rule"}"#.into(),
                }),
                ("GET", "/proxies") => {
                    let ai = self.ai_selected.lock().unwrap().clone();
                    let hy2 = self.hy2_selected.lock().unwrap().clone();
                    Ok(ControllerResponse {
                        status: 200,
                        body: serde_json::json!({"proxies": {
                            "PROXY": {"type": "Selector", "now": "HK01", "all": ["HK01"]},
                            "AI": {"type": "Selector", "now": ai, "all": ["AIdead", "AIbackup"]},
                            "hy2": {"type": "Selector", "now": hy2, "all": ["hy2dead", "hy2alt"]},
                            "HK01": {"type": "Shadowsocks"},
                            "AIdead": {"type": "Shadowsocks"},
                            "AIbackup": {"type": "Shadowsocks"},
                            "hy2dead": {"type": "Hysteria2"},
                            "hy2alt": {"type": "Hysteria2"}
                        }})
                        .to_string(),
                    })
                }
                ("GET", path) if path.contains("/delay?") => {
                    let node = path
                        .trim_start_matches("/proxies/")
                        .split('/')
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    self.probed.lock().unwrap().push(node.clone());
                    if node == "AIdead" || node == "hy2dead" {
                        return Err(error("timeout"));
                    }
                    Ok(ControllerResponse {
                        status: 200,
                        body: r#"{"delay":30}"#.into(),
                    })
                }
                ("PUT", path) if path.starts_with("/proxies/") => {
                    let group = path.trim_start_matches("/proxies/").to_owned();
                    let name = serde_json::from_str::<serde_json::Value>(&request.body.unwrap())
                        .unwrap()["name"]
                        .as_str()
                        .unwrap()
                        .to_owned();
                    if group == "AI" {
                        *self.ai_selected.lock().unwrap() = name.clone();
                    } else if group == "hy2" {
                        *self.hy2_selected.lock().unwrap() = name.clone();
                    }
                    self.switches.lock().unwrap().push((group, name));
                    Ok(ControllerResponse {
                        status: 204,
                        body: String::new(),
                    })
                }
                _ => panic!("unexpected request: {request:?}"),
            }
        }
    }

    let policy = FailoverPolicy {
        enabled: true,
        target_groups: Vec::new(),
        failure_threshold: 2,
        cooldown_secs: 300,
    };
    let cancel = AtomicBool::new(false);

    // 1. Only MATCH,PROXY active: hy2dead is untouched across repeated cycles.
    let ai_sel = Arc::new(Mutex::new("AIdead".into()));
    let hy2_sel = Arc::new(Mutex::new("hy2dead".into()));
    let switches = Arc::new(Mutex::new(Vec::new()));
    let probed = Arc::new(Mutex::new(Vec::new()));
    let mut client = MihomoClient::new(MultiGroupTransport {
        ai_selected: ai_sel.clone(),
        hy2_selected: hy2_sel.clone(),
        switches: switches.clone(),
        probed: probed.clone(),
    });
    let mut tracker = failover::FailoverTracker::default();
    let primary_only = vec!["PROXY".to_owned()];
    for ts in [1_000, 1_030] {
        let ev = failover::evaluate_failover_cycle(
            &mut client,
            &policy,
            &mut tracker,
            ts,
            Some("prof-1".into()),
            &[],
            Some(&primary_only),
            &std::collections::HashMap::new(),
            baseline,
            || Ok(()),
            &cancel,
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap();
        assert!(ev.is_none());
    }
    assert!(switches.lock().unwrap().is_empty());
    assert!(
        probed.lock().unwrap().iter().all(|n| n == "HK01"),
        "unused hy2 and AI must not be probed when only PROXY is referenced"
    );

    // 2. With AI referenced by a routing rule, 2 consecutive failures switch AI -> AIbackup,
    // while unused hy2 remains untouched.
    let with_ai = vec!["PROXY".to_owned(), "AI".to_owned()];
    let first = failover::evaluate_failover_cycle(
        &mut client,
        &policy,
        &mut tracker,
        1_060,
        Some("prof-1".into()),
        &[],
        Some(&with_ai),
        &std::collections::HashMap::new(),
        baseline,
        || Ok(()),
        &cancel,
        Instant::now() + Duration::from_secs(30),
    )
    .unwrap();
    assert!(first.is_none());
    let second = failover::evaluate_failover_cycle(
        &mut client,
        &policy,
        &mut tracker,
        1_090,
        Some("prof-1".into()),
        &[],
        Some(&with_ai),
        &std::collections::HashMap::new(),
        baseline,
        || Ok(()),
        &cancel,
        Instant::now() + Duration::from_secs(30),
    )
    .unwrap()
    .expect("rule-referenced AI group must fail over after threshold");
    assert_eq!(second.group, "AI");
    assert_eq!(second.previous, "AIdead");
    assert_eq!(second.selected, "AIbackup");
    assert_eq!(*ai_sel.lock().unwrap(), "AIbackup");
    assert_eq!(*hy2_sel.lock().unwrap(), "hy2dead");
    assert!(probed.lock().unwrap().iter().all(|n| !n.starts_with("hy2")));
}

#[test]
fn clear_failover_history_persists_without_erasing_policy_or_reports() {
    let directory = Scratch::new();
    let paths = crate::config::DataPaths::new(&directory.0);
    let ts = now();
    std::fs::create_dir_all(paths.config_dir()).unwrap();
    paths.ensure_private_runtime_dir().unwrap();
    std::fs::write(
        paths.automation_file(),
        serde_json::json!({
            "version": 1,
            "observe_enabled": true,
            "active_probes_enabled": true,
            "failover_policy": {
                "enabled": true,
                "target_groups": ["PROXY"],
                "failure_threshold": 3,
                "cooldown_secs": 600
            }
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        paths.doctor_history_file(),
        serde_json::json!({
            "version": 1,
            "history": [{
                "id": 1,
                "captured_at": ts,
                "completed_at": ts,
                "findings": [],
                "measurements": [],
                "groups": [],
                "cancelled": false,
                "partial": false,
                "background": false,
                "plan": null,
                "outcome": null,
                "explanation": null
            }],
            "failover_history": [{
                "id": "ev-1",
                "timestamp": ts,
                "group": "hy2",
                "previous": "hy2-1",
                "selected": "hy2-2",
                "reason": "consecutive_failures:2",
                "profile_id": "prof-1",
                "reverted": true
            }]
        })
        .to_string(),
    )
    .unwrap();

    let mut service = Service::new(directory.0.clone());
    assert_eq!(service.snapshot().failover_history.len(), 1);
    assert_eq!(service.snapshot().history.len(), 1);

    let cleared = service
        .handle(Command::ClearFailoverHistory, directory.context())
        .unwrap();
    assert!(cleared.failover_history.is_empty());
    assert_eq!(cleared.history.len(), 1);
    assert!(cleared.observe);
    assert!(cleared.active_probes);
    assert!(cleared.failover_policy.enabled);
    assert_eq!(cleared.failover_policy.target_groups, vec!["PROXY"]);

    let restarted = Service::new(directory.0.clone());
    assert!(restarted.snapshot().failover_history.is_empty());
    assert_eq!(restarted.snapshot().history.len(), 1);
    assert!(restarted.snapshot().failover_policy.enabled);
}

#[test]
fn tcp_controller_context_supports_readonly_check_and_baseline_without_unix_socket() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let scratch = Scratch::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let secret = "test-win-secret".to_owned();
    let expected_auth = format!("Authorization: Bearer {secret}");

    let server = std::thread::spawn(move || {
        for _ in 0..8 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 1024];
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
            }
            let req = String::from_utf8_lossy(&raw);
            assert!(
                req.contains(&expected_auth),
                "TCP controller request must send bearer secret: {req}"
            );
            let body = if req.starts_with("GET /version ") {
                r#"{"version":"v1.19.36"}"#
            } else if req.starts_with("GET /configs ") {
                r#"{"mode":"rule","tun":{"enable":false},"dns":{"enable":false},"ipv6":true}"#
            } else if req.starts_with("GET /proxies ") {
                r#"{"proxies":{"DIRECT":{"name":"DIRECT","type":"Direct","history":[]},"PROXY":{"name":"PROXY","type":"Selector","now":"DIRECT","all":["DIRECT"],"history":[]}}}"#
            } else {
                r#"{}"#
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let mut context = scratch.context();
    context.controller = Some((addr, secret));
    let report = run_readonly_check(&context).unwrap();
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.code == "core" && f.severity == Severity::Pass),
        "expected core Pass finding via TCP controller, got {:?}",
        report.findings
    );
    assert!(
        !report.findings.iter().any(|f| f.code == "check_failed"),
        "TCP controller check must not fail: {:?}",
        report.findings
    );
    drop(server);
}
