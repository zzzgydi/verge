//! End-to-end tests driving the real MCP Streamable HTTP endpoint (`tools/call`)
//! against a real `verge-tapd` temporary-capture subprocess over loopback.
//!
//! Boundary note:
//! Real `tap_control(action = "start", confirmed = true)` enters `Backend::start_diagnosis`,
//! which requires a live Mihomo core in `Rule` mode (`reload_mihomo_for_tap`) and a
//! host-trusted MitM CA (`check_ca_trusted` against the OS keychain/trust store).
//! To remain strictly isolated (temporary directory + loopback only, never touching user
//! data, system proxy, OS trust store, host services, or real networks), these tests
//! exercise `tap_control(action = "start")` validation and confirmation gating over MCP
//! HTTP, and simulate only the host-CA/Mihomo attach boundary (spawning the real
//! `verge-tapd --temporary-capture` subprocess and registering its `Diagnosis` lease and
//! `TapRuntimeInjection`, matching `super::tests::live_tap_temporary_session`). Every
//! subsequent MCP call flows end-to-end through HTTP `POST /mcp` -> `McpServerHandle` ->
//! `DaemonMcpBackend` -> `Backend` -> `TapClient` -> real `verge-tapd`.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Diagnosis, targeted_config};
use crate::{
    daemon::{
        Backend, DaemonEvent, generate_secret,
        mcp::{DaemonMcpBackend, handle_commit, handle_task},
        tap::{
            TapCaptureConfig, TapCommand, TapCommandOutput, TapRuntimeInjection, TapSessionStatus,
            TapSettingsPatch, allocate_loopback_port, record_tap_diagnostics_capability,
            tap_data_dir,
        },
        tests::{temp_socket_dir, test_backend},
        tray::TrayState,
    },
    domain::{
        AppCommand, AppError, ErrorCode, MCP_SCOPE_READ, MCP_SCOPE_WRITE, McpAccessMode,
        McpCallKind, McpSettings, McpSnapshot,
    },
    i18n::Lang,
    ipc::IpcServer,
    mcp::backend::TapControlArgs,
    pages::settings::mcp::{matches_current_tap_instance, parse_tap_flow_audit},
    tap::{TapScopeMode, client::TapClient, sidecar::TapdProcess},
};

const PERSISTENT_SETTINGS_SENTINEL: &[u8] = b"{\"fixture\":\"persistent-settings\"}";
const PERSISTENT_RULES_SENTINEL: &str = r#"{"groups":[{"id":"saved-rule","name":"Saved","enabled":true,"source":"saved.example.com resHeaders://x-saved=1"}],"values":{},"breakpoints":[]}"#;

struct AttachedTemporarySession {
    instance_id: String,
    proxy_addr: String,
    api_addr: String,
    ui_token: String,
}

// Only host-side actions (e.g. GUI takeover) bypass the MCP HTTP endpoint.
type HostAction = Box<dyn FnOnce(&mut Backend) + Send>;

struct LiveTapMcpHarness {
    port: u16,
    owner_token: String,
    other_token: String,
    http: reqwest::blocking::Client,
    next_rpc_id: AtomicU64,
    ctl_tx: Option<mpsc::Sender<HostAction>>,
    pump_thread: Option<thread::JoinHandle<Backend>>,
    ipc_server: Arc<IpcServer>,
    socket: PathBuf,
    root: PathBuf,
    tap_dir: PathBuf,
}

impl LiveTapMcpHarness {
    fn new(name: &str, initial_regular_config: TapCaptureConfig) -> Self {
        let (mut backend, root) = test_backend(name);

        let tap_dir = tap_data_dir(&root);
        fs::create_dir_all(&tap_dir).unwrap();
        fs::write(tap_dir.join("settings.json"), PERSISTENT_SETTINGS_SENTINEL).unwrap();
        fs::write(tap_dir.join("rules.json"), PERSISTENT_RULES_SENTINEL).unwrap();

        backend
            .execute_tap(TapCommand::UpdateConfig {
                config: initial_regular_config,
            })
            .unwrap();

        let socket = unique_sock(name);
        let (ipc_server, _incoming) = IpcServer::bind(&socket).unwrap();
        let (event_tx, event_rx) = mpsc::channel();
        backend
            .mcp
            .attach_backend(Arc::new(DaemonMcpBackend::new(event_tx.clone())));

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
        let snapshot = backend.mcp.snapshot();
        assert!(snapshot.running, "MCP HTTP listener failed to start");
        let owner_token = snapshot
            .static_token
            .expect("static token generated on enable");
        let (other_token, _, _) = backend
            .mcp
            .shared_state()
            .issue_oauth_tokens(
                "other-mcp-client".into(),
                "Other MCP Client".into(),
                vec![MCP_SCOPE_READ.into(), MCP_SCOPE_WRITE.into()],
                Some(format!("http://127.0.0.1:{port}/mcp")),
            )
            .unwrap();

        let (ctl_tx, ctl_rx) = mpsc::channel::<HostAction>();
        let pump_server = ipc_server.clone();
        let pump_tx = event_tx;
        let pump_thread = thread::spawn(move || {
            let mut tray_state = TrayState::new();
            loop {
                loop {
                    match ctl_rx.try_recv() {
                        Ok(action) => action(&mut backend),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return backend,
                    }
                }
                match event_rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(DaemonEvent::McpTask(task)) => {
                        handle_task(&mut backend, &pump_server, &mut tray_state, &pump_tx, *task);
                    }
                    Ok(DaemonEvent::McpCommit(commit)) => {
                        handle_commit(&mut backend, &pump_server, &mut tray_state, *commit);
                    }
                    Ok(_) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            backend
        });

        let http = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();

        Self {
            port,
            owner_token,
            other_token,
            http,
            next_rpc_id: AtomicU64::new(1),
            ctl_tx: Some(ctl_tx),
            pump_thread: Some(pump_thread),
            ipc_server,
            socket,
            root,
            tap_dir,
        }
    }

    fn call_raw(&self, token: &str, name: &str, arguments: Value) -> (u16, Value) {
        let id = self.next_rpc_id.fetch_add(1, Ordering::Relaxed);
        let resp = self
            .http
            .post(format!("http://127.0.0.1:{}/mcp", self.port))
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .body(
                serde_json::to_vec(&json!({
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
        let text = resp.text().unwrap();
        let body = serde_json::from_str::<Value>(&text)
            .unwrap_or_else(|err| panic!("non-JSON MCP response ({status}): {err}: {text}"));
        (status, body)
    }

    fn call_ok(&self, name: &str, arguments: Value) -> Value {
        let (status, body) = self.call_raw(&self.owner_token, name, arguments);
        assert_eq!(status, 200, "{name} HTTP status {status}: {body}");
        assert_eq!(
            body["result"]["isError"], false,
            "{name} returned MCP error: {body}"
        );
        body["result"]["structuredContent"].clone()
    }

    fn call_err(&self, token: &str, name: &str, arguments: Value) -> String {
        let (status, body) = self.call_raw(token, name, arguments);
        assert_eq!(status, 200, "{name} HTTP status {status}: {body}");
        assert_eq!(
            body["result"]["isError"], true,
            "{name} unexpectedly succeeded: {body}"
        );
        body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn on_host<T: Send + 'static>(&self, f: impl FnOnce(&mut Backend) -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        self.ctl_tx
            .as_ref()
            .unwrap()
            .send(Box::new(move |backend| {
                tx.send(f(backend)).unwrap();
            }))
            .unwrap();
        rx.recv_timeout(Duration::from_secs(15))
            .expect("test backend stopped responding")
    }

    fn attach_temporary_session(
        &self,
        args: TapControlArgs,
        upstream_port: u16,
    ) -> AttachedTemporarySession {
        let owner_token = self.owner_token.clone();
        let tap_dir = self.tap_dir.clone();
        let tapd_binary = tapd_binary_from_env();
        self.on_host(
            move |backend| -> Result<AttachedTemporarySession, AppError> {
                backend.reap_tap_if_exited();
                let auth = backend
                    .mcp
                    .shared_state()
                    .authenticate_bearer(&owner_token)
                    .ok_or_else(|| {
                        AppError::new(ErrorCode::PermissionDenied, "invalid owner bearer token")
                    })?;
                let config = targeted_config(&backend.settings.get().tap, &args)?;
                let lease = Diagnosis::new(&auth, args.ttl_secs, Instant::now())?;
                let mut process = TapdProcess::spawn_with_mode(
                    &tapd_binary,
                    &tap_dir,
                    upstream_port,
                    &config,
                    true,
                )?;
                let ready = process.ready().clone();
                let client = TapClient::new(&ready.api_addr, &ready.ui_token)?;
                let live_status = client.status()?;
                assert!(
                    live_status.temporary_capture
                        && live_status.diagnostics
                        && live_status.capture_count == 0,
                    "unexpected temporary verge-tapd status: {live_status:?}"
                );
                let capability =
                    record_tap_diagnostics_capability(&tapd_binary, live_status.diagnostics);
                if let Err(err) = client.patch_settings(&TapSettingsPatch {
                    bypass_hosts: Some(config.bypass_hosts.clone()),
                    paused: None,
                    storage_mb: Some(config.storage_mb),
                }) {
                    process.stop();
                    return Err(err);
                }

                let instance_id = generate_secret()?;
                let proxy_port = process.proxy_port();
                backend
                    .profiles
                    .set_tap_injection(Some(TapRuntimeInjection {
                        diagnostic_intersection: true,
                        tap_proxy_port: proxy_port,
                        return_port: upstream_port,
                        config,
                    }));
                let rules_lock = backend.tap.rules_lock();
                let mut live_creds = rules_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                backend.tap.set_process_locked(&mut live_creds, process);
                backend.tap.running_binary = Some(tapd_binary);
                backend.tap.running_diagnostics = capability;
                backend.tap.instance_id = Some(instance_id.clone());
                backend.tap.diagnosis = Some(lease.activated(Instant::now()));
                // Mirror launch_tap(): temporary capture keeps persistent rules edits on disk.
                *live_creds = None;
                drop(live_creds);

                Ok(AttachedTemporarySession {
                    instance_id,
                    proxy_addr: ready.proxy_addr,
                    api_addr: ready.api_addr,
                    ui_token: ready.ui_token,
                })
            },
        )
        .unwrap()
    }

    fn execute_tap(&self, command: TapCommand) -> Result<TapCommandOutput, AppError> {
        self.on_host(move |backend| backend.execute_tap(command))
    }

    fn tap_status_direct(&self) -> TapSessionStatus {
        let TapCommandOutput::Status(status) = self.execute_tap(TapCommand::GetStatus).unwrap()
        else {
            panic!("expected TapCommandOutput::Status");
        };
        *status
    }

    fn expire_diagnosis_lease(&self) {
        self.on_host(|backend| backend.tap.diagnosis.as_mut().unwrap().deadline = Instant::now());
    }

    fn mcp_snapshot(&self) -> McpSnapshot {
        self.on_host(|backend| backend.mcp.snapshot())
    }

    fn saved_tap_config(&self) -> TapCaptureConfig {
        self.on_host(|backend| backend.settings.get().tap.clone())
    }

    fn has_tap_injection(&self) -> bool {
        self.on_host(|backend| backend.profiles.tap_injection().is_some())
    }

    fn assert_persistent_fixtures_intact(&self) {
        assert_eq!(
            fs::read(self.tap_dir.join("settings.json")).unwrap(),
            PERSISTENT_SETTINGS_SENTINEL
        );
        assert_eq!(
            fs::read_to_string(self.tap_dir.join("rules.json")).unwrap(),
            PERSISTENT_RULES_SENTINEL
        );
    }

    fn assert_no_temporary_capture_dir(&self) {
        assert!(
            !fs::read_dir(&self.tap_dir).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".temporary-capture-")
            }),
            "temporary capture directory was not cleaned up under {}",
            self.tap_dir.display()
        );
    }
}

impl Drop for LiveTapMcpHarness {
    fn drop(&mut self) {
        drop(self.ctl_tx.take());
        if let Some(handle) = self.pump_thread.take()
            && let Ok(mut backend) = handle.join()
        {
            backend.shutdown();
        }
        self.ipc_server.shutdown();
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn tapd_binary_from_env() -> PathBuf {
    let raw = std::env::var_os("VERGE_TAPD_PATH")
        .filter(|v| !v.is_empty())
        .expect("VERGE_TAPD_PATH must point to a diagnostics/temporary-capture enabled verge-tapd binary");
    let path = PathBuf::from(raw);
    assert!(
        path.is_file(),
        "VERGE_TAPD_PATH does not point to a file: {}",
        path.display()
    );
    path
}

fn unique_sock(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    temp_socket_dir().join(format!("vtap-e2e-{tag}-{}-{seq}.sock", std::process::id()))
}

fn pick_free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn temporary_start_args(ttl_secs: u64) -> TapControlArgs {
    TapControlArgs {
        action: "start".into(),
        ttl_secs: Some(ttl_secs),
        domains: Some(vec!["chat.example.com".into()]),
        processes: Some(vec!["client".into()]),
        ..Default::default()
    }
}

fn assert_no_secrets(label: &str, text: &str, secrets: &[&str]) {
    for secret in secrets {
        assert!(
            !text.contains(secret),
            "{label} leaked secret `{secret}` in: {text}"
        );
    }
}

#[test]
#[ignore = "requires a diagnostics and temporary-capture enabled VERGE_TAPD_PATH"]
fn live_tap_mcp_temporary_session_wait_inspect_redaction_and_audit() {
    let regular_config = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        domains: vec!["saved.example.com".into()],
        bypass_hosts: vec!["bypass.example.com".into()],
        clear_on_start: true,
        ..Default::default()
    };
    let harness = LiveTapMcpHarness::new("tap-mcp-flow", regular_config);

    // 1. Real MCP HTTP validation and confirmation gate for temporary start.
    let bad_ttl = harness.call_err(
        &harness.owner_token,
        "tap_control",
        json!({
            "action": "start",
            "ttl_secs": 901,
            "domains": ["chat.example.com"]
        }),
    );
    assert!(!bad_ttl.is_empty());

    let start_gate = harness.call_ok(
        "tap_control",
        json!({
            "action": "start",
            "ttl_secs": 60,
            "domains": ["chat.example.com"],
            "processes": ["client"]
        }),
    );
    assert_eq!(start_gate["applied"], false);
    assert_eq!(start_gate["needs_confirmation"], true);
    assert_eq!(start_gate["risk"], "high");

    // 2. Bind synthetic loopback origin and attach real temporary-capture verge-tapd
    //    (simulating only the host-CA + Mihomo reload start boundary).
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin_port = origin.local_addr().unwrap().port();
    let session = harness.attach_temporary_session(temporary_start_args(60), origin_port);
    let instance_id = session.instance_id.clone();

    // 3. Verify scoped temporary session state over real MCP HTTP tools/call.
    let status = harness.call_ok("tap_status", json!({}));
    assert_eq!(status["running"], true);
    assert_eq!(status["paused"], false);
    assert_eq!(status["instance_id"], instance_id);
    assert_eq!(status["scope_mode"], "targeted");
    assert_eq!(status["diagnostics_capability"], "supported");
    assert!(status["compatibility_hint"].is_null());
    assert_eq!(status["diagnosis"]["taken_over"], false);
    assert!(status["diagnosis"]["remaining_secs"].as_u64().unwrap() > 0);
    assert!(status["diagnosis"]["max_remaining_secs"].as_u64().unwrap() > 0);

    let cfg = harness.call_ok("tap_get_config", json!({}));
    assert_eq!(cfg["running"], true);
    assert_eq!(cfg["scope_mode"], "targeted");
    assert_eq!(cfg["domains"], json!(["chat.example.com"]));
    assert_eq!(cfg["processes"], json!(["client"]));
    assert_eq!(cfg["bypass_hosts"], json!(["bypass.example.com"]));

    // Regular-only mutations/reads are blocked during temporary capture.
    for (tool, args) in [
        (
            "tap_update_scope",
            json!({ "add_domains": ["other.example.com"] }),
        ),
        ("tap_get_rules", json!({})),
        ("tap_update_rules", json!({ "groups": [] })),
        (
            "tap_compose",
            json!({ "url": "http://127.0.0.1:12345/ping", "confirmed": true }),
        ),
    ] {
        let _ = harness.call_err(&harness.owner_token, tool, args);
    }

    // Instance ID and credential isolation over real MCP HTTP.
    let _ = harness.call_err(&harness.owner_token, "tap_list_flows", json!({}));
    let _ = harness.call_err(
        &harness.owner_token,
        "tap_list_flows",
        json!({ "instance_id": "deadbeef" }),
    );
    let _ = harness.call_err(
        &harness.other_token,
        "tap_list_flows",
        json!({ "instance_id": instance_id }),
    );
    let _ = harness.call_err(
        &harness.other_token,
        "tap_wait_events",
        json!({ "instance_id": instance_id, "after_seq": 0, "timeout_ms": 50 }),
    );
    let _ = harness.call_err(
        &harness.other_token,
        "tap_control",
        json!({ "action": "renew", "instance_id": instance_id, "ttl_secs": 120 }),
    );

    // Owner can renew, pause, and resume over MCP HTTP.
    let renewed = harness.call_ok(
        "tap_control",
        json!({
            "action": "renew",
            "instance_id": instance_id,
            "ttl_secs": 120
        }),
    );
    assert_eq!(renewed["applied"], true);
    assert!(renewed["diagnosis"]["remaining_secs"].as_u64().unwrap() > 60);

    let paused = harness.call_ok(
        "tap_control",
        json!({ "action": "pause", "instance_id": instance_id }),
    );
    assert_eq!(paused["paused"], true);
    let resumed = harness.call_ok(
        "tap_control",
        json!({ "action": "resume", "instance_id": instance_id }),
    );
    assert_eq!(resumed["paused"], false);

    // 4. Send a synthetic loopback HTTP POST with streaming SSE response through real verge-tapd.
    let (release_tx, release_rx) = mpsc::channel();
    let req_body =
        r#"{"business":"selected","token":"hidden-key","password":"my-secret-password"}"#;
    let upstream = thread::spawn(move || {
        let (mut conn, _) = origin.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(&conn);
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        let mut received = vec![0u8; req_body.len()];
        reader.read_exact(&mut received).unwrap();
        assert_eq!(received, req_body.as_bytes());
        conn.write_all(
            b"HTTP/1.1 200 OK\r\n\
              Connection: close\r\n\
              Content-Type: text/event-stream\r\n\
              Set-Cookie: sid=resp-secret-cookie\r\n\
              X-Resp-Demo: resp-header-only\r\n\r\n\
              : connected\n\n\
              data: reply-only\n\n",
        )
        .unwrap();
        conn.flush().unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    });

    let mut proxy_socket = TcpStream::connect(&session.proxy_addr).unwrap();
    write!(
        proxy_socket,
        "POST http://127.0.0.1:12345/private/v1/chat?note=query-only&api_key=sk-secret-query-999 HTTP/1.1\r\n\
         Host: 127.0.0.1:12345\r\n\
         Connection: close\r\n\
         Authorization: Bearer super-secret-bearer-token\r\n\
         Cookie: session=super-secret-cookie\r\n\
         X-Demo: header-only\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n\
         {req_body}",
        req_body.len()
    )
    .unwrap();
    proxy_socket.flush().unwrap();

    let all_payload_secrets = [
        "private",
        "query-only",
        "sk-secret-query-999",
        "super-secret-bearer-token",
        "super-secret-cookie",
        "header-only",
        "resp-secret-cookie",
        "resp-header-only",
        "selected",
        "hidden-key",
        "my-secret-password",
        "reply-only",
    ];

    // 5. Exercise `tap_wait_events` over real MCP HTTP (arrival -> first_sse_event -> timeout -> completed).
    let arrived = harness.call_ok(
        "tap_wait_events",
        json!({
            "instance_id": instance_id,
            "after_seq": 0,
            "timeout_ms": 3000
        }),
    );
    assert_eq!(arrived["timed_out"], false);
    let flow_id = arrived["events"][0]["id"]
        .as_i64()
        .expect("captured flow id");
    assert!(flow_id > 0);

    let live_wait = harness.call_ok(
        "tap_wait_events",
        json!({
            "instance_id": instance_id,
            "flow_id": flow_id,
            "until": "first_sse_event",
            "timeout_ms": 3000
        }),
    );
    assert_eq!(live_wait["timed_out"], false);
    assert_eq!(live_wait["flow_snapshot"]["capture_active"], true);
    assert_eq!(
        live_wait["flow_snapshot"]["stream_progress"]["sse_comment_count"],
        1
    );
    assert!(live_wait["flow_snapshot"]["timing"]["first_body_byte_ms"].is_number());
    assert_no_secrets(
        "tap_wait_events(first_sse_event)",
        &live_wait.to_string(),
        &all_payload_secrets,
    );

    // Waiting for completion while origin holds the SSE stream must time out cleanly.
    let pending_done = harness.call_ok(
        "tap_wait_events",
        json!({
            "instance_id": instance_id,
            "flow_id": flow_id,
            "until": "completed",
            "timeout_ms": 30
        }),
    );
    assert_eq!(pending_done["timed_out"], true);

    // Release upstream origin and wait for completion.
    release_tx.send(()).unwrap();
    upstream.join().unwrap();
    let mut drain = Vec::new();
    proxy_socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    proxy_socket.read_to_end(&mut drain).unwrap();

    let completed = harness.call_ok(
        "tap_wait_events",
        json!({
            "instance_id": instance_id,
            "flow_id": flow_id,
            "until": "completed",
            "timeout_ms": 3000
        }),
    );
    assert_eq!(completed["timed_out"], false);
    assert_eq!(completed["flow_snapshot"]["capture_active"], false);
    assert_eq!(
        completed["flow_snapshot"]["timing"]["transport_mode"],
        "upstream_proxy"
    );
    assert_eq!(
        completed["flow_snapshot"]["timing"]["end_reason"],
        "completed"
    );
    assert!(completed["flow_snapshot"]["timing"]["body_end_ms"].is_number());
    assert_no_secrets(
        "tap_wait_events(completed)",
        &completed.to_string(),
        &all_payload_secrets,
    );

    // 6. On-demand reads and redaction via real MCP HTTP `tools/call`.
    let listed = harness.call_ok("tap_list_flows", json!({ "instance_id": instance_id }));
    assert_eq!(listed["flows"][0]["id"], flow_id);
    assert!(listed["flows"][0].get("path").is_none());
    assert_no_secrets("tap_list_flows", &listed.to_string(), &all_payload_secrets);

    let searched = harness.call_ok(
        "tap_search_flows",
        json!({ "instance_id": instance_id, "host": "127.0.0.1" }),
    );
    assert_eq!(searched["flows"][0]["id"], flow_id);
    assert_no_secrets(
        "tap_search_flows",
        &searched.to_string(),
        &all_payload_secrets,
    );

    let single = harness.call_ok(
        "tap_get_flow",
        json!({ "instance_id": instance_id, "id": flow_id }),
    );
    assert_eq!(single["id"], flow_id);
    assert!(single["upstream_protocol"].is_string());
    assert!(single.get("path").is_none());
    assert_no_secrets("tap_get_flow", &single.to_string(), &all_payload_secrets);

    // Metadata-only inspect omits every sensitive section.
    let meta_only = harness.call_ok(
        "tap_inspect_flow",
        json!({ "instance_id": instance_id, "id": flow_id }),
    );
    assert!(meta_only["available"].is_object());
    assert!(
        meta_only.get("sections").is_none()
            || meta_only["sections"]
                .as_object()
                .is_some_and(|m| m.is_empty())
    );
    assert_no_secrets(
        "tap_inspect_flow(metadata)",
        &meta_only.to_string(),
        &all_payload_secrets,
    );

    // Path + query on-demand read returns path and safe query while redacting secret query values.
    let path_query = harness.call_ok(
        "tap_inspect_flow",
        json!({
            "instance_id": instance_id,
            "id": flow_id,
            "include_path": true,
            "include_query": true
        }),
    );
    assert_eq!(path_query["path"], "/private/v1/chat");
    let query_str = path_query["query"].as_str().expect("query returned");
    assert!(query_str.contains("query-only"), "query was: {query_str}");
    assert_no_secrets(
        "tap_inspect_flow(path+query)",
        &path_query.to_string(),
        &[
            "sk-secret-query-999",
            "super-secret-bearer-token",
            "super-secret-cookie",
            "header-only",
            "resp-secret-cookie",
            "resp-header-only",
            "selected",
            "hidden-key",
            "my-secret-password",
            "reply-only",
        ],
    );

    // Request + response headers on-demand read keeps safe headers and redacts Authorization/Cookie/Set-Cookie.
    let headers = harness.call_ok(
        "tap_inspect_flow",
        json!({
            "instance_id": instance_id,
            "id": flow_id,
            "include_request_headers": true,
            "include_response_headers": true
        }),
    );
    let headers_json = headers.to_string();
    assert!(
        headers["request_headers"]
            .to_string()
            .contains("header-only")
    );
    assert!(
        headers["response_headers"]
            .to_string()
            .contains("resp-header-only")
    );
    assert_no_secrets(
        "tap_inspect_flow(headers)",
        &headers_json,
        &[
            "private",
            "query-only",
            "sk-secret-query-999",
            "super-secret-bearer-token",
            "super-secret-cookie",
            "resp-secret-cookie",
            "selected",
            "hidden-key",
            "my-secret-password",
            "reply-only",
        ],
    );

    // Paginated request body on-demand read reconstructs safe fields while redacting secret JSON keys.
    let mut offset = 0usize;
    let mut body_text = String::new();
    let mut pages = 0usize;
    loop {
        let page = harness.call_ok(
            "tap_inspect_flow",
            json!({
                "instance_id": instance_id,
                "id": flow_id,
                "include_request_body": true,
                "max_body_bytes": 8,
                "request_body_offset": offset
            }),
        );
        pages += 1;
        assert!(
            pages <= req_body.len(),
            "request body pagination did not terminate"
        );
        assert_eq!(page["sections"].as_object().unwrap().len(), 1);
        assert!(page.get("response_body").is_none());
        assert!(page.get("sse_events").is_none());
        assert!(page.get("query").is_none());
        assert!(page.get("request_headers").is_none());
        assert!(page.get("path").is_none());
        body_text.push_str(page["request_body"]["text"].as_str().unwrap());
        let Some(next) = page["sections"]["request_body"]["next_offset"].as_u64() else {
            break;
        };
        assert!(next as usize > offset);
        offset = next as usize;
    }
    assert!(pages >= 2, "expected paginated request body reads");
    assert!(body_text.contains("selected"), "body_text={body_text}");
    assert_no_secrets(
        "tap_inspect_flow(request_body)",
        &body_text,
        &["hidden-key", "my-secret-password"],
    );

    // SSE on-demand read returns event data without leaking other sections.
    let sse = harness.call_ok(
        "tap_inspect_flow",
        json!({
            "instance_id": instance_id,
            "id": flow_id,
            "include_sse": true
        }),
    );
    assert_eq!(sse["sse_events"][0]["data"], "reply-only");
    assert!(sse.get("request_body").is_none());
    assert_no_secrets(
        "tap_inspect_flow(sse)",
        &sse.to_string(),
        &[
            "private",
            "query-only",
            "sk-secret-query-999",
            "super-secret-bearer-token",
            "super-secret-cookie",
            "header-only",
            "resp-secret-cookie",
            "resp-header-only",
            "selected",
            "hidden-key",
            "my-secret-password",
        ],
    );

    // 7. Audit localization & secret hygiene across the entire MCP audit log.
    let live_status = harness.tap_status_direct();
    let audit_entries = harness.mcp_snapshot().recent_calls;
    assert!(!audit_entries.is_empty());

    let mut parsed_scopes = Vec::new();
    let mut saw_get_flow_audit = false;
    for entry in &audit_entries {
        assert_no_secrets(
            &format!("audit entry {} ({})", entry.id, entry.target),
            &entry.summary,
            &all_payload_secrets,
        );
        assert!(
            !entry.summary.contains(&session.ui_token)
                && !entry.summary.contains(&harness.owner_token)
                && !entry.summary.contains(&harness.other_token),
            "audit summary leaked credential: {}",
            entry.summary
        );
        if entry.ok
            && entry.kind == McpCallKind::Tool
            && matches!(entry.target.as_str(), "tap_get_flow" | "tap_inspect_flow")
        {
            let locator = parse_tap_flow_audit(entry)
                .unwrap_or_else(|| panic!("audit entry not locatable: {:?}", entry));
            assert_eq!(locator.instance_id, instance_id);
            assert_eq!(locator.flow_id, flow_id);
            assert!(matches_current_tap_instance(
                &live_status,
                &locator.instance_id
            ));
            if entry.target == "tap_get_flow" {
                saw_get_flow_audit = true;
            }
            parsed_scopes.push(locator.read_scope.display(Lang::En));
        }
    }
    assert!(saw_get_flow_audit, "expected tap_get_flow audit locator");
    assert!(
        parsed_scopes.iter().any(|s| s.contains("metadata")),
        "missing metadata scope in {parsed_scopes:?}"
    );
    assert!(
        parsed_scopes
            .iter()
            .any(|s| s.contains("path") && s.contains("query")),
        "missing path+query scope in {parsed_scopes:?}"
    );
    assert!(
        parsed_scopes
            .iter()
            .any(|s| s.contains("request headers") && s.contains("response headers")),
        "missing headers scope in {parsed_scopes:?}"
    );
    assert!(
        parsed_scopes.iter().any(|s| s.contains("request body")),
        "missing request body scope in {parsed_scopes:?}"
    );
    assert!(
        parsed_scopes.iter().any(|s| s.contains("SSE")),
        "missing SSE scope in {parsed_scopes:?}"
    );

    // 8. MCP stop confirmation gate and clean stop via real MCP HTTP.
    let stop_gate = harness.call_ok(
        "tap_control",
        json!({ "action": "stop", "instance_id": instance_id }),
    );
    assert_eq!(stop_gate["applied"], false);
    assert_eq!(stop_gate["needs_confirmation"], true);

    let stopped = harness.call_ok(
        "tap_control",
        json!({
            "action": "stop",
            "instance_id": instance_id,
            "confirmed": true
        }),
    );
    assert_eq!(stopped["applied"], true);
    assert_eq!(stopped["running"], false);
    assert!(stopped["instance_id"].is_null());
    assert!(stopped["diagnosis"].is_null());

    // After stop, previous instance ID no longer matches current capture, verge-tapd has exited,
    // temporary storage is removed, and regular preferences + persistent fixtures remain intact.
    let stopped_status = harness.tap_status_direct();
    assert!(!matches_current_tap_instance(&stopped_status, &instance_id));
    assert!(!harness.has_tap_injection());
    assert!(
        TapClient::new(&session.api_addr, &session.ui_token)
            .unwrap()
            .status()
            .is_err()
    );
    harness.assert_no_temporary_capture_dir();
    harness.assert_persistent_fixtures_intact();
    let post_cfg = harness.call_ok("tap_get_config", json!({}));
    assert_eq!(post_cfg["running"], false);
    assert_eq!(post_cfg["scope_mode"], "all_http");
    assert_eq!(post_cfg["domains"], json!(["saved.example.com"]));
}

#[test]
#[ignore = "requires a diagnostics and temporary-capture enabled VERGE_TAPD_PATH"]
fn live_tap_mcp_expiration_takeover_and_preferences() {
    let initial_regular = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        domains: vec!["initial-saved.example".into()],
        bypass_hosts: vec!["keep-bypass.example".into()],
        clear_on_start: true,
        ..Default::default()
    };
    let harness = LiveTapMcpHarness::new("tap-mcp-lifecycle", initial_regular);

    // --- Lifecycle A: Expiration cleans up temporary capture and restores regular preferences ---
    let return_port_a = allocate_loopback_port().unwrap();
    let session_a = harness.attach_temporary_session(temporary_start_args(60), return_port_a);
    let client_a = TapClient::new(&session_a.api_addr, &session_a.ui_token).unwrap();
    assert!(client_a.status().unwrap().temporary_capture);

    // User edits regular preferences while temporary capture is active: must persist without
    // mutating the active temporary scope.
    let updated_regular_a = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        domains: vec!["saved-during-temp.example".into()],
        bypass_hosts: vec!["keep-bypass.example".into()],
        clear_on_start: true,
        ..Default::default()
    };
    let TapCommandOutput::Status(live_after_edit) = harness
        .execute_tap(TapCommand::UpdateConfig {
            config: updated_regular_a.clone(),
        })
        .unwrap()
    else {
        panic!("expected TapCommandOutput::Status");
    };
    assert_eq!(
        live_after_edit.active_config().domains,
        ["chat.example.com"]
    );
    assert_eq!(live_after_edit.config, updated_regular_a);
    assert_eq!(harness.saved_tap_config(), updated_regular_a);

    let live_mcp_cfg = harness.call_ok("tap_get_config", json!({}));
    assert_eq!(live_mcp_cfg["scope_mode"], "targeted");
    assert_eq!(live_mcp_cfg["domains"], json!(["chat.example.com"]));

    // Expire the lease and observe reaping through real MCP HTTP `tap_status`.
    harness.expire_diagnosis_lease();
    let expired_status = harness.call_ok("tap_status", json!({}));
    assert_eq!(expired_status["running"], false);
    assert!(expired_status["instance_id"].is_null());
    assert!(expired_status["diagnosis"].is_null());
    assert_eq!(expired_status["scope_mode"], "all_http");

    let _ = harness.call_err(
        &harness.owner_token,
        "tap_list_flows",
        json!({ "instance_id": session_a.instance_id }),
    );
    assert!(!harness.has_tap_injection());
    assert!(client_a.status().is_err());
    harness.assert_no_temporary_capture_dir();
    harness.assert_persistent_fixtures_intact();

    let restored_cfg_a = harness.call_ok("tap_get_config", json!({}));
    assert_eq!(restored_cfg_a["running"], false);
    assert_eq!(restored_cfg_a["scope_mode"], "all_http");
    assert_eq!(
        restored_cfg_a["domains"],
        json!(["saved-during-temp.example"])
    );
    assert_eq!(harness.saved_tap_config(), updated_regular_a);

    // --- Lifecycle B: Takeover survives lease expiry, revokes MCP access, and preserves preferences ---
    let return_port_b = allocate_loopback_port().unwrap();
    let session_b = harness.attach_temporary_session(temporary_start_args(60), return_port_b);
    let client_b = TapClient::new(&session_b.api_addr, &session_b.ui_token).unwrap();
    assert!(client_b.status().unwrap().temporary_capture);

    // Stale instance IDs are rejected for both TakeOver and StopInstance.
    assert_eq!(
        harness
            .execute_tap(TapCommand::TakeOver {
                instance_id: "stale".into(),
            })
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    assert_eq!(
        harness
            .execute_tap(TapCommand::StopInstance {
                instance_id: "stale".into(),
            })
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );

    let updated_regular_b = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        domains: vec!["saved-after-takeover.example".into()],
        bypass_hosts: vec!["keep-bypass.example".into()],
        clear_on_start: true,
        ..Default::default()
    };
    harness
        .execute_tap(TapCommand::UpdateConfig {
            config: updated_regular_b.clone(),
        })
        .unwrap();

    // User takes over the temporary session.
    harness
        .execute_tap(TapCommand::TakeOver {
            instance_id: session_b.instance_id.clone(),
        })
        .unwrap();

    // Advancing deadline past expiry must NOT stop a taken-over session.
    harness.expire_diagnosis_lease();
    let taken_over_status = harness.call_ok("tap_status", json!({}));
    assert_eq!(taken_over_status["running"], true);
    assert_eq!(taken_over_status["instance_id"], session_b.instance_id);
    assert_eq!(taken_over_status["diagnosis"]["taken_over"], true);
    assert_eq!(taken_over_status["diagnosis"]["remaining_secs"], 0);
    assert_eq!(taken_over_status["diagnosis"]["max_remaining_secs"], 0);
    assert!(client_b.status().unwrap().temporary_capture);

    // Original MCP owner can no longer read, wait, renew, stop, or mutate regular scope.
    for (tool, args) in [
        (
            "tap_list_flows",
            json!({ "instance_id": session_b.instance_id }),
        ),
        (
            "tap_wait_events",
            json!({
                "instance_id": session_b.instance_id,
                "after_seq": 0,
                "timeout_ms": 50
            }),
        ),
        (
            "tap_control",
            json!({
                "action": "renew",
                "instance_id": session_b.instance_id,
                "ttl_secs": 60
            }),
        ),
        (
            "tap_control",
            json!({
                "action": "stop",
                "instance_id": session_b.instance_id,
                "confirmed": true
            }),
        ),
        (
            "tap_update_scope",
            json!({ "add_domains": ["blocked.example.com"] }),
        ),
    ] {
        let _ = harness.call_err(&harness.owner_token, tool, args);
    }

    // User stops the taken-over session by matching instance ID.
    harness
        .execute_tap(TapCommand::StopInstance {
            instance_id: session_b.instance_id.clone(),
        })
        .unwrap();

    let final_status = harness.call_ok("tap_status", json!({}));
    assert_eq!(final_status["running"], false);
    assert!(final_status["instance_id"].is_null());
    assert!(final_status["diagnosis"].is_null());
    assert!(!harness.has_tap_injection());
    assert!(client_b.status().is_err());
    harness.assert_no_temporary_capture_dir();
    harness.assert_persistent_fixtures_intact();

    let final_cfg = harness.call_ok("tap_get_config", json!({}));
    assert_eq!(final_cfg["running"], false);
    assert_eq!(final_cfg["scope_mode"], "targeted");
    assert_eq!(
        final_cfg["domains"],
        json!(["saved-after-takeover.example"])
    );
    assert_eq!(harness.saved_tap_config(), updated_regular_b);
}
