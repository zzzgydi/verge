use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::domain::ErrorCode;

use super::{
    cert::{ca_cert_path, export_ca_pem},
    client::{TapClient, parse_sse_frame},
    sidecar::{
        TAPD_BINARY_NAME, TapdProcess, allocate_loopback_port, managed_tapd_path,
        resolve_dev_sibling_tapd, resolve_tapd_binary, tap_config_dir, tap_config_mock_dir,
        tap_config_rules_path, tap_data_dir, tap_runtime_dir, tap_updates_dir,
    },
    types::{
        TapCaptureConfig, TapComposeRequest, TapDiagnosticsCapability, TapFlowFilter,
        TapFlowSummary, TapScopeMode, TapSessionStatus, TapSettingsPatch, TapStatusResponse,
        TapStreamEvent, TapUpstreamMode, merge_flows,
    },
};

fn temp_test_dir(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("verge-tap-{label}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn sample_flow(id: i64, commit_seq: i64, status: i32) -> TapFlowSummary {
    TapFlowSummary {
        diagnostics: Default::default(),
        id,
        commit_seq,
        method: "GET".into(),
        scheme: "https".into(),
        host: "api.example.com".into(),
        path: format!("/items/{id}"),
        status,
        protocol: "HTTP/2.0".into(),
        content_type: "application/json".into(),
        req_size: 12,
        res_size: 128,
        duration_ms: 42,
        is_websocket: false,
        ws_frame_count: 0,
        is_sse: false,
        sse_event_count: 0,
        matched_rules: vec![],
        created_at: "2026-12-25T00:00:00Z".into(),
    }
}

#[test]
fn capture_config_validation_and_normalization() {
    let defaults = TapCaptureConfig::default();
    assert_eq!(defaults.scope_mode, TapScopeMode::Targeted);
    assert!(defaults.block_quic);
    assert!(defaults.clear_on_start);
    assert_eq!(defaults.storage_mb, 256);
    defaults.validate().unwrap();

    for bad_mb in [0, 15, 10_241] {
        let cfg = TapCaptureConfig {
            storage_mb: bad_mb,
            ..TapCaptureConfig::default()
        };
        assert_eq!(cfg.validate().unwrap_err().code, ErrorCode::InvalidInput);
    }

    for ok_mb in [16, 10_240] {
        let cfg = TapCaptureConfig {
            storage_mb: ok_mb,
            ..TapCaptureConfig::default()
        };
        cfg.validate().unwrap();
    }

    let raw = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        upstream_mode: TapUpstreamMode::MihomoLoopback,
        domains: vec![
            "  *.example.com ".into(),
            "".into(),
            "   ".into(),
            "*.example.com".into(),
            "api.openai.com".into(),
        ],
        processes: vec!["  Google Chrome  ".into(), "".into(), "curl".into()],
        bypass_hosts: vec!["  bank.example.com".into(), " ".into()],
        block_quic: true,
        clear_on_start: false,
        storage_mb: 512,
    };
    raw.validate().unwrap();
    let normalized = raw.normalized();
    assert!(!normalized.clear_on_start);
    assert_eq!(
        normalized.domains,
        vec!["*.example.com".to_owned(), "api.openai.com".to_owned()]
    );
    assert_eq!(
        normalized.processes,
        vec!["Google Chrome".to_owned(), "curl".to_owned()]
    );
    assert_eq!(normalized.bypass_hosts, vec!["bank.example.com".to_owned()]);

    for injection in [
        "a.com,DIRECT",
        "(a.com)",
        "a.com\nMATCH,DIRECT",
        "a.com\r",
        "a.com\x07",
    ] {
        let bad_domain = TapCaptureConfig {
            domains: vec![injection.into()],
            ..TapCaptureConfig::default()
        };
        assert_eq!(
            bad_domain.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let bad_process = TapCaptureConfig {
            processes: vec![injection.into()],
            ..TapCaptureConfig::default()
        };
        assert_eq!(
            bad_process.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );

        let bad_bypass = TapCaptureConfig {
            bypass_hosts: vec![injection.into()],
            ..TapCaptureConfig::default()
        };
        assert_eq!(
            bad_bypass.validate().unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }
}

#[test]
fn capture_config_clear_on_start_serde_defaults_and_override() {
    let legacy_json = r#"{
        "scope_mode": "targeted",
        "upstream_mode": "mihomo_loopback",
        "domains": ["api.example.com"],
        "processes": [],
        "bypass_hosts": [],
        "block_quic": false,
        "storage_mb": 128
    }"#;
    let from_json: TapCaptureConfig = serde_json::from_str(legacy_json).unwrap();
    assert!(from_json.clear_on_start);
    assert!(!from_json.block_quic);
    assert_eq!(from_json.storage_mb, 128);

    let legacy_yaml = r#"
scope_mode: all_http
upstream_mode: direct
domains: []
processes: []
bypass_hosts: []
block_quic: true
storage_mb: 512
"#;
    let from_yaml: TapCaptureConfig = serde_yaml::from_str(legacy_yaml).unwrap();
    assert!(from_yaml.clear_on_start);
    assert_eq!(from_yaml.scope_mode, TapScopeMode::AllHttp);

    let disabled_json = r#"{"clear_on_start": false, "storage_mb": 256}"#;
    let disabled_from_json: TapCaptureConfig = serde_json::from_str(disabled_json).unwrap();
    assert!(!disabled_from_json.clear_on_start);

    let disabled_yaml = "clear_on_start: false\nstorage_mb: 256\n";
    let disabled_from_yaml: TapCaptureConfig = serde_yaml::from_str(disabled_yaml).unwrap();
    assert!(!disabled_from_yaml.clear_on_start);
}

#[test]
fn merge_flows_deduplicates_keeps_higher_seq_sorts_desc_and_caps() {
    let mut existing = vec![
        sample_flow(2, 10, 0),
        sample_flow(1, 5, 200),
        sample_flow(4, 20, 200),
    ];
    let incoming = vec![
        sample_flow(2, 15, 200),
        sample_flow(4, 18, 500),
        sample_flow(3, 12, 201),
        sample_flow(5, 25, 204),
    ];

    merge_flows(&mut existing, incoming, 3);

    let ids: Vec<i64> = existing.iter().map(|flow| flow.id).collect();
    assert_eq!(ids, vec![5, 4, 3]);
    assert_eq!(existing[1].commit_seq, 20);
    assert_eq!(existing[1].status, 200);

    merge_flows(&mut existing, [sample_flow(2, 15, 200)], 10);
    let updated = existing.iter().find(|flow| flow.id == 2).unwrap();
    assert_eq!(updated.commit_seq, 15);
    assert_eq!(updated.status, 200);
}

#[test]
fn parse_sse_frame_handles_all_six_event_types() {
    let flow_json = r#"{"id":42,"commit_seq":7,"method":"POST","scheme":"https","host":"api.openai.com","path":"/v1/responses","status":200,"protocol":"HTTP/2.0","content_type":"text/event-stream","req_size":100,"res_size":500,"duration_ms":300,"is_websocket":false,"ws_frame_count":0,"is_sse":true,"sse_event_count":3,"matched_rules":[{"group":"default","action":"header","line":2}],"created_at":"2026-12-25T00:00:00Z"}"#;
    match parse_sse_frame("flow", flow_json).unwrap() {
        TapStreamEvent::Flow(summary) => {
            assert_eq!(summary.id, 42);
            assert_eq!(summary.commit_seq, 7);
            assert_eq!(summary.matched_rules.len(), 1);
            assert_eq!(summary.matched_rules[0].line, Some(2));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let sse_json = r#"{"commit_seq":8,"flow_id":42,"count":1,"total":4,"truncated":false,"events":[{"truncated":false,"offset_ms":15,"event":"message","id":"evt-1","data":"hello"}]}"#;
    match parse_sse_frame("sse", sse_json).unwrap() {
        TapStreamEvent::Sse(update) => {
            assert_eq!(update.flow_id, 42);
            assert_eq!(update.total, 4);
            assert_eq!(update.events.len(), 1);
            assert_eq!(update.events[0].id.as_deref(), Some("evt-1"));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let ws_json =
        r#"{"commit_seq":9,"flow_id":43,"count":2,"total":2,"truncated":false,"last_frame_seq":2}"#;
    match parse_sse_frame("ws", ws_json).unwrap() {
        TapStreamEvent::Ws(update) => {
            assert_eq!(update.flow_id, 43);
            assert_eq!(update.last_frame_seq, Some(2));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    assert_eq!(
        parse_sse_frame("cursor", r#"{"commit_seq":12}"#),
        Some(TapStreamEvent::Cursor { commit_seq: 12 })
    );
    assert_eq!(
        parse_sse_frame("reset", r#"{"commit_seq":99}"#),
        Some(TapStreamEvent::Reset { commit_seq: 99 })
    );
    assert_eq!(
        parse_sse_frame("breakpoints", r#"{"pending_count":3}"#),
        Some(TapStreamEvent::Breakpoints { pending_count: 3 })
    );
    assert_eq!(parse_sse_frame("unknown", "{}"), None);
    assert_eq!(parse_sse_frame("cursor", "not-json"), None);
}

#[test]
fn resolve_tapd_binary_follows_precedence() {
    let dir = temp_test_dir("resolve");
    let data_dir = dir.join("data");
    let resources = dir.join("resources");
    let env_bin = dir.join("override").join(TAPD_BINARY_NAME);
    let managed_bin = managed_tapd_path(&data_dir);
    let bundled_bin = resources.join("bin").join(TAPD_BINARY_NAME);
    let bundled_sidecar = resources.join("sidecar").join(TAPD_BINARY_NAME);
    let bundled_flat = resources.join(TAPD_BINARY_NAME);

    for path in [
        &env_bin,
        &managed_bin,
        &bundled_bin,
        &bundled_sidecar,
        &bundled_flat,
    ] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"stub").unwrap();
    }

    assert_eq!(
        resolve_tapd_binary(Some(env_bin.clone()), &data_dir, Some(&resources)),
        Some(env_bin.clone())
    );
    assert_eq!(
        resolve_tapd_binary(
            Some(dir.join("missing-binary")),
            &data_dir,
            Some(&resources)
        ),
        Some(managed_bin.clone())
    );

    fs::remove_file(&managed_bin).unwrap();
    assert_eq!(
        resolve_tapd_binary(None, &data_dir, Some(&resources)),
        Some(bundled_bin.clone())
    );

    fs::remove_file(&bundled_bin).unwrap();
    assert_eq!(
        resolve_tapd_binary(None, &data_dir, Some(&resources)),
        Some(bundled_sidecar.clone())
    );

    fs::remove_file(&bundled_sidecar).unwrap();
    assert_eq!(
        resolve_tapd_binary(None, &data_dir, Some(&resources)),
        Some(bundled_flat.clone())
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn resolve_dev_sibling_tapd_climbs_multiple_ancestors() {
    let dir = temp_test_dir("dev-sibling");
    let workspace = dir.join("workspace");
    let manifest_dir = workspace.join("verge").join("apps").join("verge");
    let dev_bundle_macos = workspace
        .join("verge")
        .join("dist")
        .join("Verge Dev.app")
        .join("Contents")
        .join("MacOS");
    let sibling_bin = workspace
        .join("verge-tap")
        .join("bin")
        .join(TAPD_BINARY_NAME);

    fs::create_dir_all(&manifest_dir).unwrap();
    fs::create_dir_all(&dev_bundle_macos).unwrap();
    assert_eq!(
        resolve_dev_sibling_tapd(&[manifest_dir.clone(), dev_bundle_macos.clone()]),
        None
    );

    fs::create_dir_all(sibling_bin.parent().unwrap()).unwrap();
    fs::write(&sibling_bin, b"stub").unwrap();

    assert_eq!(
        resolve_dev_sibling_tapd(&[manifest_dir]),
        Some(sibling_bin.clone())
    );
    assert_eq!(
        resolve_dev_sibling_tapd(&[dev_bundle_macos]),
        Some(sibling_bin)
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn export_ca_pem_copies_valid_pem_certificate() {
    let dir = temp_test_dir("cert-export");
    let cert = ca_cert_path(&dir);
    fs::create_dir_all(cert.parent().unwrap()).unwrap();
    let pem = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
    fs::write(&cert, pem).unwrap();

    let exported = export_ca_pem(&cert, &dir.join("exports").join("verge-ca.pem")).unwrap();
    assert_eq!(fs::read_to_string(&exported).unwrap(), pem);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tap_client_sends_required_headers_and_parses_json_and_sse() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let api_addr = addr.to_string();
    let expected_host = api_addr.clone();
    let expected_token = "secret-ui-token-0123456789abcdef".to_owned();
    let server_token = expected_token.clone();

    let server = thread::spawn(move || {
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();

            let mut host_header = None;
            let mut token_header = None;
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':') {
                    let name_lower = name.trim().to_ascii_lowercase();
                    let val = value.trim().to_owned();
                    if name_lower == "host" {
                        host_header = Some(val);
                    } else if name_lower == "x-tap-token" {
                        token_header = Some(val);
                    } else if name_lower == "content-length" {
                        content_length = val.parse().unwrap_or(0);
                    }
                }
            }
            if content_length > 0 {
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
            }

            assert_eq!(host_header.as_deref(), Some(expected_host.as_str()));
            assert_eq!(token_header.as_deref(), Some(server_token.as_str()));

            let target = request_line.split_whitespace().nth(1).unwrap_or("");
            if target == "/api/status" {
                let body = r#"{"running":true,"paused":false,"capture_count":3,"commit_seq":11,"dropped_flows":0,"storage_errors":0,"cert_download_url":"http://tap.local/ca.crt","proxy_addr":"127.0.0.1:8787","api_addr":"127.0.0.1:49152","ca_cert_path":"/tmp/ca-cert.pem","upstream":"http://127.0.0.1:18788","upstream_kind":"explicit"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            } else if target.starts_with("/api/flows?") {
                assert!(target.contains("host=api.example.com"));
                assert!(target.contains("limit=50"));
                let body = r#"{"flows":[{"id":7,"commit_seq":11,"method":"GET","scheme":"https","host":"api.example.com","path":"/v1/ping","status":200,"protocol":"HTTP/2.0","content_type":"application/json","req_size":0,"res_size":15,"duration_ms":9,"is_websocket":false,"ws_frame_count":0,"is_sse":false,"sse_event_count":0,"created_at":"2026-12-25T00:00:00Z"}],"next_cursor":7,"commit_seq":11}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            } else if target == "/api/flows/7" {
                let body = r#"{"id":7,"commit_seq":11,"method":"GET","scheme":"https","host":"api.example.com","path":"/v1/ping","status":200,"protocol":"HTTP/2.0","content_type":"application/json","req_size":0,"res_size":15,"duration_ms":9,"is_websocket":false,"ws_frame_count":0,"is_sse":false,"sse_event_count":0,"created_at":"2026-12-25T00:00:00Z","request_headers":{"Accept":["application/json"]},"response_headers":{"Content-Type":["application/json"]},"request_trailers":null,"response_trailers":null,"upstream_protocol":"h2","headers_ms":4,"sse_truncated":false,"ws_truncated":false,"capture_active":false,"sse_events":null,"request_body":{"captured_size":0,"truncated":false},"response_body":{"captured_size":15,"truncated":false}}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            } else if target == "/api/compose" {
                let body = r#"{"flow_id":8}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            } else if target.starts_with("/api/events?") {
                assert!(target.contains("after_seq=11"));
                let sse = concat!(
                    "HTTP/1.1 200 OK\r\n",
                    "Content-Type: text/event-stream; charset=utf-8\r\n",
                    "Connection: close\r\n\r\n",
                    ": connected\n\n",
                    "id: 12\n",
                    "event: flow\n",
                    "data: {\"id\":8,\"commit_seq\":12,\"method\":\"POST\",\"scheme\":\"https\",\"host\":\"api.example.com\",\"path\":\"/v1/echo\",\"status\":201,\"protocol\":\"HTTP/1.1\",\"content_type\":\"application/json\",\"req_size\":4,\"res_size\":4,\"duration_ms\":5,\"is_websocket\":false,\"ws_frame_count\":0,\"is_sse\":false,\"sse_event_count\":0,\"created_at\":\"2026-12-25T00:00:01Z\"}\n\n",
                    "id: 12\n",
                    "event: breakpoints\n",
                    "data: {\"pending_count\":1}\n\n",
                    "id: 13\n",
                    "event: cursor\n",
                    "data: {\"commit_seq\":13}\n\n",
                );
                stream.write_all(sse.as_bytes()).unwrap();
            } else {
                panic!("unexpected request target: {request_line}");
            }
            let _ = stream.flush();
        }
    });

    let client = TapClient::new(&api_addr, &expected_token).unwrap();
    let status = client.status().unwrap();
    assert!(status.running);
    assert_eq!(status.capture_count, 3);
    assert_eq!(status.commit_seq, 11);

    let page = client
        .list_flows(&TapFlowFilter {
            host: Some("api.example.com".into()),
            limit: Some(50),
            ..TapFlowFilter::default()
        })
        .unwrap();
    assert_eq!(page.flows.len(), 1);
    assert_eq!(page.flows[0].id, 7);
    assert_eq!(page.next_cursor, Some(7));

    let detail = client.get_flow(7).unwrap();
    assert_eq!(detail.summary.id, 7);
    assert_eq!(detail.upstream_protocol.as_deref(), Some("h2"));
    assert_eq!(detail.response_body.captured_size, 15);

    let composed = client
        .compose(&TapComposeRequest {
            url: "https://api.example.com/v1/echo".into(),
            method: Some("POST".into()),
            headers: None,
            body: Some("ping".into()),
        })
        .unwrap();
    assert_eq!(composed.flow_id, 8);

    let stop = Arc::new(AtomicBool::new(false));
    let mut events = Vec::new();
    client
        .stream_events(11, &TapFlowFilter::default(), true, stop, |event| {
            events.push(event);
            true
        })
        .unwrap();
    assert_eq!(events.len(), 3);
    assert!(matches!(&events[0], TapStreamEvent::Flow(flow) if flow.id == 8));
    assert_eq!(events[1], TapStreamEvent::Breakpoints { pending_count: 1 });
    assert_eq!(events[2], TapStreamEvent::Cursor { commit_seq: 13 });

    server.join().unwrap();
}

#[test]
#[ignore = "requires VERGE_TAPD_PATH pointing to a verge-tapd binary"]
fn live_verge_tapd_sidecar_handshake_status_flows_and_clean_stop() {
    let binary = std::env::var_os("VERGE_TAPD_PATH")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .expect("VERGE_TAPD_PATH must be set to a verge-tapd binary");
    assert!(
        binary.is_file(),
        "VERGE_TAPD_PATH does not point to an existing file: {}",
        binary.display()
    );

    let dir = temp_test_dir("live-smoke");
    let return_port = allocate_loopback_port().unwrap();
    let config = TapCaptureConfig::default();

    let mut process = TapdProcess::spawn(&binary, &dir, return_port, &config).unwrap();
    let ready = process.ready().clone();
    assert_eq!(ready.r#type, "ready");
    assert!(ready.pid > 0);
    assert!(!ready.api_addr.is_empty());
    assert!(!ready.proxy_addr.is_empty());
    assert!(!ready.ui_token.is_empty());
    assert!(!ready.ca_cert_path.is_empty());
    assert!(PathBuf::from(&ready.ca_cert_path).is_file());
    assert!(process.is_alive());

    let client = TapClient::new(&ready.api_addr, &ready.ui_token).unwrap();
    let status = client.status().unwrap();
    assert!(status.running);
    assert!(!status.paused);
    assert_eq!(status.upstream_kind, "explicit");

    let page = client.list_flows(&TapFlowFilter::default()).unwrap();
    assert!(page.flows.is_empty());

    client
        .patch_settings(&TapSettingsPatch {
            paused: Some(true),
            ..TapSettingsPatch::default()
        })
        .unwrap();
    assert!(client.status().unwrap().paused);
    client
        .patch_settings(&TapSettingsPatch {
            paused: Some(false),
            ..TapSettingsPatch::default()
        })
        .unwrap();
    assert!(!client.status().unwrap().paused);

    #[cfg(unix)]
    let pid = ready.pid;
    process.stop();
    assert!(!process.is_alive());

    #[cfg(unix)]
    {
        let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        assert!(!alive, "verge-tapd pid {pid} remained alive after stop()");
    }

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tap_client_sse_handles_chunked_encoding_and_prompt_idle_cancellation() {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let api_addr = addr.to_string();
    let token = "chunked-cancel-token-123456".to_owned();
    let server_done = Arc::new(AtomicBool::new(false));
    let server_done_bg = Arc::clone(&server_done);

    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.trim_end_matches(['\r', '\n']).is_empty() {
                break;
            }
        }
        let chunk = "event: cursor\ndata: {\"commit_seq\":42}\n\n";
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let frame = format!("{headers}{:x}\r\n{chunk}\r\n", chunk.len());
        let _ = stream.write_all(frame.as_bytes());
        let _ = stream.flush();
        // Hold the socket open without sending more bytes until the client stops.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !server_done_bg.load(Ordering::Relaxed) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
    });

    let client = TapClient::new(&api_addr, &token).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_trigger = Arc::clone(&stop);
    let mut received = Vec::new();
    let (got_first_tx, got_first_rx) = std::sync::mpsc::sync_channel(1);

    let stopper = thread::spawn(move || {
        got_first_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("must receive first chunked SSE event");
        thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        stop_trigger.store(true, Ordering::SeqCst);
        started
    });

    client
        .stream_events(
            0,
            &TapFlowFilter::default(),
            true,
            Arc::clone(&stop),
            |event| {
                received.push(event);
                let _ = got_first_tx.try_send(());
                true
            },
        )
        .unwrap();

    let stop_started = stopper.join().unwrap();
    let elapsed = stop_started.elapsed();
    server_done.store(true, Ordering::SeqCst);
    server.join().unwrap();

    assert_eq!(received, vec![TapStreamEvent::Cursor { commit_seq: 42 }]);
    assert!(
        elapsed < Duration::from_millis(1500),
        "idle SSE stream must exit promptly on stop flag, took {elapsed:?}"
    );
}

#[test]
fn offline_rules_missing_file_returns_empty_default_ruleset() {
    use super::TapRuleset;
    let dir = std::env::temp_dir().join(format!(
        "verge-tap-rules-missing-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let ruleset =
        super::rules::read_offline_rules(&dir).expect("missing rules.json should default");
    assert_eq!(ruleset, TapRuleset::default());
    assert!(ruleset.groups.is_empty());
    assert!(ruleset.values.is_empty());
    assert!(ruleset.breakpoints.is_empty());
    assert!(!dir.exists());
}

#[test]
fn offline_rules_write_atomic_0600_and_roundtrip_without_null_fields() {
    use super::{TapBreakpointRule, TapRuleGroup, TapRuleset};
    let dir = std::env::temp_dir().join(format!(
        "verge-tap-rules-roundtrip-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);

    // 1. Empty ruleset writes [] and {}, never null.
    let empty_saved =
        super::rules::write_offline_rules(&dir, &TapRuleset::default()).expect("write empty");
    assert_eq!(empty_saved, TapRuleset::default());
    let rules_path = super::rules::rules_file_path(&dir);
    let raw_empty: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&rules_path).expect("read rules.json")).unwrap();
    assert_eq!(raw_empty["groups"], serde_json::json!([]));
    assert_eq!(raw_empty["values"], serde_json::json!({}));
    assert_eq!(raw_empty["breakpoints"], serde_json::json!([]));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(&rules_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700, "tap data dir should be 0700");
        assert_eq!(file_mode, 0o600, "rules.json should be 0600");
    }

    // 2. Populated ruleset round-trips cleanly.
    let mut values = std::collections::BTreeMap::new();
    values.insert("mock.json".into(), r#"{"ok":true}"#.into());
    let populated = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "group-1".into(),
            name: "Debug Headers".into(),
            enabled: true,
            source: concat!(
                "# leading comment with 'unclosed quote ignored\n",
                "api.example.com resHeaders://x-debug=1 # trailing comment\n",
                "/^https:\\/\\/api\\.example\\.com\\/[a-z0-9]+/i resDelay://150\n",
                "mock.example.com resBody://(\"ok\")\n"
            )
            .into(),
        }],
        values,
        breakpoints: vec![
            TapBreakpointRule {
                id: "bp-1".into(),
                pattern: "*/v2/checkout".into(),
                stage: "request".into(),
                enabled: true,
            },
            TapBreakpointRule {
                id: "bp-2".into(),
                pattern: "api.example.com/status".into(),
                stage: "response".into(),
                enabled: false,
            },
        ],
    };

    let saved = super::rules::write_offline_rules(&dir, &populated).expect("write populated");
    assert_eq!(saved, populated);
    let loaded = super::rules::read_offline_rules(&dir).expect("read populated");
    assert_eq!(loaded, populated);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let file_mode = std::fs::metadata(&rules_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600, "rewritten rules.json must stay 0600");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_ruleset_rejects_invalid_groups_breakpoints_and_whistle_syntax() {
    use super::{TapBreakpointRule, TapRuleGroup, TapRuleset};
    use crate::domain::ErrorCode;

    let valid_group = |id: &str, name: &str, source: &str| TapRuleGroup {
        id: id.into(),
        name: name.into(),
        enabled: true,
        source: source.into(),
    };
    let valid_bp = |id: &str, pattern: &str, stage: &str| TapBreakpointRule {
        id: id.into(),
        pattern: pattern.into(),
        stage: stage.into(),
        enabled: true,
    };

    let cases: [(&str, TapRuleset); 12] = [
        (
            "empty group id",
            TapRuleset {
                groups: vec![valid_group("  ", "G", "")],
                ..TapRuleset::default()
            },
        ),
        (
            "empty group name",
            TapRuleset {
                groups: vec![valid_group("g1", "   ", "")],
                ..TapRuleset::default()
            },
        ),
        (
            "duplicate group id",
            TapRuleset {
                groups: vec![valid_group("dup", "A", ""), valid_group("dup", "B", "")],
                ..TapRuleset::default()
            },
        ),
        (
            "empty breakpoint id",
            TapRuleset {
                breakpoints: vec![valid_bp("", "api.example.com", "request")],
                ..TapRuleset::default()
            },
        ),
        (
            "duplicate breakpoint id",
            TapRuleset {
                breakpoints: vec![
                    valid_bp("bp1", "a.com", "request"),
                    valid_bp("bp1", "b.com", "response"),
                ],
                ..TapRuleset::default()
            },
        ),
        (
            "empty breakpoint pattern",
            TapRuleset {
                breakpoints: vec![valid_bp("bp1", "  ", "request")],
                ..TapRuleset::default()
            },
        ),
        (
            "bad breakpoint stage",
            TapRuleset {
                breakpoints: vec![valid_bp("bp1", "a.com", "both")],
                ..TapRuleset::default()
            },
        ),
        (
            "unbalanced double quote",
            TapRuleset {
                groups: vec![valid_group(
                    "g1",
                    "Quotes",
                    "api.example.com resBody://\"unclosed",
                )],
                ..TapRuleset::default()
            },
        ),
        (
            "unbalanced single quote",
            TapRuleset {
                groups: vec![valid_group(
                    "g1",
                    "Quotes",
                    "api.example.com resBody://'unclosed",
                )],
                ..TapRuleset::default()
            },
        ),
        (
            "unbalanced parentheses",
            TapRuleset {
                groups: vec![valid_group(
                    "g1",
                    "Parens",
                    "api.example.com resBody://(a:1))",
                )],
                ..TapRuleset::default()
            },
        ),
        (
            "unfinished trailing escape",
            TapRuleset {
                groups: vec![valid_group(
                    "g1",
                    "Escape",
                    "api.example.com resHeaders://foo\\",
                )],
                ..TapRuleset::default()
            },
        ),
        (
            "single token line missing action",
            TapRuleset {
                groups: vec![valid_group("g1", "Incomplete", "api.example.com")],
                ..TapRuleset::default()
            },
        ),
    ];

    for (label, ruleset) in cases {
        let err = super::rules::validate_ruleset(&ruleset)
            .expect_err(&format!("case '{label}' must fail validation"));
        assert_eq!(
            err.code,
            ErrorCode::InvalidInput,
            "case '{label}' error code"
        );
    }
}

#[test]
fn offline_rules_normalize_empty_breakpoint_stage_to_request() {
    use super::{TapBreakpointRule, TapRuleset};

    let dir = std::env::temp_dir().join(format!(
        "verge-tap-rules-bp-stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    let ruleset = TapRuleset {
        breakpoints: vec![
            TapBreakpointRule {
                id: "bp-empty".into(),
                pattern: "api.example.com/v1".into(),
                stage: String::new(),
                enabled: true,
            },
            TapBreakpointRule {
                id: "bp-spaces".into(),
                pattern: "api.example.com/v2".into(),
                stage: "   ".into(),
                enabled: true,
            },
            TapBreakpointRule {
                id: "bp-res".into(),
                pattern: "api.example.com/v3".into(),
                stage: "response".into(),
                enabled: false,
            },
        ],
        ..TapRuleset::default()
    };

    let saved = super::rules::write_offline_rules(&dir, &ruleset).expect("empty stage must pass");
    assert_eq!(saved.breakpoints[0].stage, "request");
    assert_eq!(saved.breakpoints[1].stage, "request");
    assert_eq!(saved.breakpoints[2].stage, "response");

    let reloaded = super::rules::read_offline_rules(&dir).expect("reload normalized rules");
    assert_eq!(reloaded, saved);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_ruleset_accepts_supported_verge_tapd_operators_and_ui_example() {
    use super::{TapRuleGroup, TapRuleset};

    let values = std::collections::BTreeMap::from([
        ("resp_hdr".into(), "x-from-values: yes".into()),
        ("body_json".into(), r#"{"ok":true}"#.into()),
    ]);
    let ruleset = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "supported".into(),
            name: "Supported Ops".into(),
            enabled: true,
            source: concat!(
                "# Exact UI syntax hint examples\n",
                "api.example.com resHeaders://x-debug=1\n",
                "api.example.com resDelay://300\n",
                "# All 10 verge-tapd operators (case-insensitive) + operator-first syntax\n",
                "api.example.com/req reqHeaders://(x-req:1) resHeaders://{resp_hdr}\n",
                "api.example.com/body resBody://{body_json} statusCode://201\n",
                "api.example.com/file file://mock/sample.json\n",
                "api.example.com/proxy proxy://127.0.0.1:8888\n",
                "api.example.com/http http://127.0.0.1:3000/api\n",
                "api.example.com/https https://staging.example.com/api\n",
                "api.example.com/bp break://request\n",
                "api.example.com/bp-default break://\n",
                "RESDELAY://0 https://operator-first.example.com\n",
            )
            .into(),
        }],
        values,
        breakpoints: Vec::new(),
    };

    super::rules::validate_ruleset(&ruleset)
        .expect("all supported verge-tapd operators and UI example must pass offline validation");
}

#[test]
fn validate_ruleset_rejects_unsupported_operators_and_invalid_numeric_ranges() {
    use super::{TapRuleGroup, TapRuleset};
    use crate::domain::ErrorCode;

    let make = |source: &str| TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g1".into(),
            name: "Checks".into(),
            enabled: true,
            source: source.into(),
        }],
        ..TapRuleset::default()
    };

    let req_delay_err = super::rules::validate_ruleset(&make("api.example.com reqDelay://300"))
        .expect_err("reqDelay://300 is unsupported in verge-tapd and must be rejected offline");
    assert_eq!(req_delay_err.code, ErrorCode::InvalidInput);
    assert!(
        req_delay_err.message.contains("unsupported action")
            && req_delay_err.message.contains("reqDelay://300"),
        "expected clear unsupported action message, got: {}",
        req_delay_err.message
    );

    for (label, source) in [
        ("unknown operator", "api.example.com fooBar://1"),
        ("missing scheme", "api.example.com not-an-operator"),
        (
            "undefined Values ref",
            "api.example.com resHeaders://{x-debug:1}",
        ),
        ("non-numeric resDelay", "api.example.com resDelay://abc"),
        ("negative resDelay", "api.example.com resDelay://-1"),
        ("overflow resDelay", "api.example.com resDelay://1000000"),
        ("non-numeric statusCode", "api.example.com statusCode://ok"),
        ("low statusCode", "api.example.com statusCode://199"),
        ("high statusCode", "api.example.com statusCode://600"),
        ("bad break stage", "api.example.com break://both"),
        ("parent dir file", "api.example.com file://../secret.txt"),
    ] {
        let err = super::rules::validate_ruleset(&make(source))
            .expect_err(&format!("case '{label}' must fail offline validation"));
        assert_eq!(err.code, ErrorCode::InvalidInput, "case '{label}'");
    }
}

#[test]
fn live_progress_ignores_stale_updates_and_preserves_observed_zero() {
    let mut row = TapFlowSummary::default();
    let TapStreamEvent::Ws(mut update)=parse_sse_frame("ws",r#"{"flow_id":1,"commit_seq":10,"total":4,"count":1,"res_size":300,"truncated":true,"timing":{"first_body_byte_ms":0}}"#).unwrap() else {panic!("expected ws")};
    row.apply_live_update(&update, true);
    update.commit_seq = 9;
    update.total = 3;
    update.res_size = Some(11);
    row.apply_live_update(&update, true);
    assert_eq!(
        (row.commit_seq, row.ws_frame_count, row.res_size),
        (10, 4, 300)
    );
    assert!(row.diagnostics.ws_truncated);
    assert_eq!(row.diagnostics.timing.unwrap().first_body_byte_ms, Some(0));
    assert_eq!(row.diagnostics.headers_ms, None);
}

#[test]
fn tap_diagnostics_capability_distinguishes_unknown_supported_and_legacy() {
    let legacy_status: TapStatusResponse =
        serde_json::from_str(r#"{"running":true,"paused":false,"capture_count":1}"#).unwrap();
    assert!(!legacy_status.diagnostics);
    assert_eq!(
        TapDiagnosticsCapability::from_status_flag(legacy_status.diagnostics),
        TapDiagnosticsCapability::Legacy
    );

    let modern_status: TapStatusResponse =
        serde_json::from_str(r#"{"running":true,"diagnostics":true,"capture_count":1}"#).unwrap();
    assert!(modern_status.diagnostics);
    assert_eq!(
        TapDiagnosticsCapability::from_status_flag(modern_status.diagnostics),
        TapDiagnosticsCapability::Supported
    );

    let session_0_1_0: TapSessionStatus =
        serde_json::from_str(r#"{"binary_available":true,"version":"0.1.0"}"#).unwrap();
    assert_eq!(session_0_1_0.version.as_deref(), Some("0.1.0"));
    assert_eq!(
        session_0_1_0.diagnostics_capability,
        TapDiagnosticsCapability::Unknown
    );
}

#[test]
fn tap_paths_separate_authoritative_config_and_runtime_layout() {
    let data_dir = PathBuf::from("/tmp/verge-tap-layout-check");

    assert_eq!(
        tap_config_dir(&data_dir),
        data_dir.join("config").join("tap")
    );
    assert_eq!(
        tap_config_rules_path(&data_dir),
        data_dir.join("config").join("tap").join("rules.json")
    );
    assert_eq!(
        tap_config_mock_dir(&data_dir),
        data_dir.join("config").join("tap").join("mock")
    );
    assert_eq!(
        tap_runtime_dir(&data_dir),
        data_dir.join("runtime").join("tap")
    );
    assert_eq!(tap_data_dir(&data_dir), tap_runtime_dir(&data_dir));
    assert_eq!(
        ca_cert_path(&data_dir),
        data_dir.join("runtime").join("tap").join("ca-cert.pem")
    );
    assert_eq!(
        managed_tapd_path(&data_dir),
        data_dir.join("runtime").join("bin").join(TAPD_BINARY_NAME)
    );
    assert_eq!(
        tap_updates_dir(&data_dir),
        data_dir.join("runtime").join("updates")
    );
}

#[test]
fn sync_tap_config_to_runtime_mirrors_rules_json_and_preserves_runtime_assets() {
    use super::{TapBreakpointRule, TapRuleGroup, TapRuleset};

    let data_dir = temp_test_dir("sync-rules");
    let config_dir = tap_config_dir(&data_dir);
    let runtime_dir = tap_runtime_dir(&data_dir);

    let ruleset = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g-sync".into(),
            name: "Sync Group".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-synced=1".into(),
        }],
        values: std::collections::BTreeMap::from([("v1".into(), "ok".into())]),
        breakpoints: vec![TapBreakpointRule {
            id: "bp-sync".into(),
            pattern: "api.example.com/pay".into(),
            stage: "request".into(),
            enabled: true,
        }],
    };
    super::rules::write_offline_rules(&config_dir, &ruleset).expect("write authoritative rules");

    // Pre-existing runtime assets (CA cert, flow store) must survive pre-start sync untouched.
    fs::create_dir_all(&runtime_dir).unwrap();
    let ca_path = ca_cert_path(&data_dir);
    let flows_path = runtime_dir.join("flows.sqlite");
    fs::write(&ca_path, b"ca-cert-fixture").unwrap();
    fs::write(&flows_path, b"flows-fixture").unwrap();

    super::rules::sync_tap_config_to_runtime(&data_dir).expect("sync should succeed");

    let runtime_rules_path = super::rules::rules_file_path(&runtime_dir);
    assert!(runtime_rules_path.is_file());
    let mirrored = super::rules::read_offline_rules(&runtime_dir).expect("read mirrored rules");
    assert_eq!(mirrored, ruleset);
    assert_eq!(fs::read(&ca_path).unwrap(), b"ca-cert-fixture");
    assert_eq!(fs::read(&flows_path).unwrap(), b"flows-fixture");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir_mode = fs::metadata(&runtime_dir).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(&runtime_rules_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700, "runtime/tap dir should be 0700");
        assert_eq!(file_mode, 0o600, "runtime/tap/rules.json should be 0600");
    }

    let _ = fs::remove_dir_all(data_dir);
}

#[test]
fn sync_tap_config_to_runtime_resets_stale_runtime_rules_when_config_missing() {
    use super::{TapRuleGroup, TapRuleset};

    let data_dir = temp_test_dir("sync-reset-stale");
    let runtime_dir = tap_runtime_dir(&data_dir);

    let stale = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "stale".into(),
            name: "Stale".into(),
            enabled: true,
            source: "stale.example.com resDelay://50".into(),
        }],
        ..TapRuleset::default()
    };
    super::rules::write_offline_rules(&runtime_dir, &stale).expect("seed stale runtime rules");
    assert!(!tap_config_rules_path(&data_dir).exists());

    super::rules::sync_tap_config_to_runtime(&data_dir).expect("sync without config rules");

    #[cfg(unix)]
    let runtime_rules_path = super::rules::rules_file_path(&runtime_dir);
    let synced = super::rules::read_offline_rules(&runtime_dir).expect("read reset runtime rules");
    assert_eq!(synced, TapRuleset::default());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let file_mode = fs::metadata(&runtime_rules_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600, "reset runtime rules.json should be 0600");
    }

    let _ = fs::remove_dir_all(data_dir);
}

#[test]
fn sync_tap_config_to_runtime_mirrors_nested_mock_tree_and_prunes_deletions() {
    let data_dir = temp_test_dir("sync-mock-tree");
    let src_mock = tap_config_mock_dir(&data_dir);
    let dst_mock = tap_runtime_dir(&data_dir).join("mock");

    fs::create_dir_all(src_mock.join("v1").join("nested")).unwrap();
    fs::write(src_mock.join("root.json"), br#"{"v":1}"#).unwrap();
    fs::write(
        src_mock.join("v1").join("nested").join("body.json"),
        br#"{"nested":true}"#,
    )
    .unwrap();

    super::rules::sync_tap_config_to_runtime(&data_dir).expect("initial mock sync");

    assert_eq!(fs::read(dst_mock.join("root.json")).unwrap(), br#"{"v":1}"#);
    assert_eq!(
        fs::read(dst_mock.join("v1").join("nested").join("body.json")).unwrap(),
        br#"{"nested":true}"#
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let file_mode = fs::metadata(dst_mock.join("v1").join("nested").join("body.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600, "mirrored mock file should be 0600");
    }

    // Mutate source mock tree and plant extra stale runtime files/dirs.
    fs::write(src_mock.join("root.json"), br#"{"v":2}"#).unwrap();
    fs::write(src_mock.join("added.txt"), b"fresh").unwrap();
    fs::remove_dir_all(src_mock.join("v1")).unwrap();
    fs::write(dst_mock.join("stale.json"), b"old").unwrap();
    fs::create_dir_all(dst_mock.join("stale-dir")).unwrap();
    fs::write(dst_mock.join("stale-dir").join("orphan.json"), b"orphan").unwrap();

    super::rules::sync_tap_config_to_runtime(&data_dir).expect("incremental mock sync");

    assert_eq!(fs::read(dst_mock.join("root.json")).unwrap(), br#"{"v":2}"#);
    assert_eq!(fs::read(dst_mock.join("added.txt")).unwrap(), b"fresh");
    assert!(!dst_mock.join("v1").exists());
    assert!(!dst_mock.join("stale.json").exists());
    assert!(!dst_mock.join("stale-dir").exists());

    // Deleting the entire config/tap/mock/ directory removes runtime/tap/mock/.
    fs::remove_dir_all(&src_mock).unwrap();
    super::rules::sync_tap_config_to_runtime(&data_dir).expect("prune removed mock dir");
    assert!(!dst_mock.exists());

    let _ = fs::remove_dir_all(data_dir);
}

#[cfg(unix)]
#[test]
fn sync_tap_config_to_runtime_rejects_symlinks_in_mock_and_rules() {
    use std::os::unix::fs::symlink;

    let data_dir = temp_test_dir("sync-symlink-reject");
    let outside_secret = data_dir.join("outside-secret.txt");
    fs::write(&outside_secret, b"top-secret").unwrap();

    // Seed runtime/tap/rules.json so we can verify failed sync does not overwrite it.
    let runtime_dir = tap_runtime_dir(&data_dir);
    let existing = super::TapRuleset {
        groups: vec![super::TapRuleGroup {
            id: "existing".into(),
            name: "Existing".into(),
            enabled: true,
            source: "keep.example.com resDelay://10".into(),
        }],
        ..super::TapRuleset::default()
    };
    super::rules::write_offline_rules(&runtime_dir, &existing).unwrap();

    // 1. Symlink nested inside config/tap/mock/ must be rejected before mutating runtime/tap/.
    let src_mock_sub = tap_config_mock_dir(&data_dir).join("sub");
    fs::create_dir_all(&src_mock_sub).unwrap();
    symlink(&outside_secret, src_mock_sub.join("escape.json")).unwrap();

    let err = super::rules::sync_tap_config_to_runtime(&data_dir)
        .expect_err("nested symlink inside config/tap/mock/ must fail");
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(
        !runtime_dir
            .join("mock")
            .join("sub")
            .join("escape.json")
            .exists()
    );
    assert_eq!(
        super::rules::read_offline_rules(&runtime_dir).unwrap(),
        existing
    );

    // 2. Symlinked config/tap/mock/ directory itself must be rejected.
    fs::remove_dir_all(tap_config_mock_dir(&data_dir)).unwrap();
    let outside_dir = data_dir.join("outside-dir");
    fs::create_dir_all(&outside_dir).unwrap();
    symlink(&outside_dir, tap_config_mock_dir(&data_dir)).unwrap();

    let err = super::rules::sync_tap_config_to_runtime(&data_dir)
        .expect_err("symlinked config/tap/mock/ must fail");
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    // 3. Symlinked config/tap/rules.json must be rejected.
    fs::remove_file(tap_config_mock_dir(&data_dir)).unwrap();
    symlink(&outside_secret, tap_config_rules_path(&data_dir)).unwrap();

    let err = super::rules::sync_tap_config_to_runtime(&data_dir)
        .expect_err("symlinked config/tap/rules.json must fail");
    assert_eq!(err.code, ErrorCode::ValidationFailed);

    let _ = fs::remove_dir_all(data_dir);
}

#[test]
fn save_tap_rules_locked_dual_writes_on_live_success_and_preserves_config_on_reject() {
    use super::{TapRuleGroup, TapRuleset};

    let data_dir = temp_test_dir("live-dual-write");
    let config_dir = tap_config_dir(&data_dir);

    let first_ruleset = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g1".into(),
            name: "Live Group".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-live=1".into(),
        }],
        ..TapRuleset::default()
    };
    let rejected_ruleset = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g2".into(),
            name: "Rejected Group".into(),
            enabled: true,
            source: "api.example.com resDelay://100".into(),
        }],
        ..TapRuleset::default()
    };
    let expected_first_body = serde_json::to_string(&first_ruleset).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let api_addr = listener.local_addr().unwrap().to_string();
    let token = "dual-write-test-token-123456".to_owned();
    let server_body = expected_first_body.clone();

    let server = thread::spawn(move || {
        for attempt in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(
                request_line.starts_with("PUT /api/rules "),
                "unexpected request line: {request_line}"
            );
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            if content_length > 0 {
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
            }

            let response = if attempt == 0 {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    server_body.len(),
                    server_body
                )
            } else {
                let err_body = r#"{"error":"sidecar rejected rule"}"#;
                format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    err_body.len(),
                    err_body
                )
            };
            stream.write_all(response.as_bytes()).unwrap();
            let _ = stream.flush();
        }
    });

    // 1. Live PUT succeeds -> returned ruleset is persisted to authoritative config/tap/rules.json.
    let saved =
        super::rules::save_tap_rules_locked(&config_dir, Some((&api_addr, &token)), &first_ruleset)
            .expect("live dual-write should succeed");
    assert_eq!(saved, first_ruleset);
    assert_eq!(
        super::rules::read_offline_rules(&config_dir).expect("read persisted config rules"),
        first_ruleset
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(tap_config_rules_path(&data_dir))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 2. Live PUT fails -> error is returned and config/tap/rules.json remains untouched.
    let err = super::rules::save_tap_rules_locked(
        &config_dir,
        Some((&api_addr, &token)),
        &rejected_ruleset,
    )
    .expect_err("sidecar rejection must fail live dual-write");
    assert_eq!(err.code, ErrorCode::InvalidInput);
    assert_eq!(
        super::rules::read_offline_rules(&config_dir).expect("config rules must stay intact"),
        first_ruleset
    );

    server.join().unwrap();
    let _ = fs::remove_dir_all(data_dir);
}

#[test]
fn offline_tap_rule_validation_aligns_with_tapd_pattern_and_action_checks() {
    use super::{TapBreakpointRule, TapRuleGroup, TapRuleset};

    let bad_lines = [
        // Invalid patterns
        "$ resDelay://10",
        "https:// resDelay://10",
        "/[unclosed/ resDelay://10",
        "/(unclosed/ resDelay://10",
        "/*bad/ resDelay://10",
        // Invalid reqHeaders / resHeaders
        "api.example.com reqHeaders://(Bad Header:x)",
        "api.example.com reqHeaders://(Host:evil.example)",
        "api.example.com resHeaders://(Content-Length:10)",
        "api.example.com resHeaders://({\"x\":{\"nested\":true}})",
        // Invalid http / https targets
        "api.example.com https://user:pass@upstream.example/path",
        "api.example.com http://upstream.example/path#frag",
        "api.example.com http://upstream.example:0/path",
        // Invalid proxy targets
        "api.example.com proxy://127.0.0.1",
        "api.example.com proxy://127.0.0.1:8080/path",
        // Virtual /mock/ traversal
        "api.example.com file:///mock/../../etc/passwd",
    ];

    for line in bad_lines {
        let ruleset = TapRuleset {
            groups: vec![TapRuleGroup {
                id: "g-bad".into(),
                name: "Bad".into(),
                enabled: true,
                source: line.into(),
            }],
            ..TapRuleset::default()
        };
        assert_eq!(
            super::rules::validate_ruleset(&ruleset).unwrap_err().code,
            ErrorCode::InvalidInput,
            "expected offline validation to reject: {line}"
        );
    }

    // Invalid breakpoint regex pattern must also be rejected offline.
    let bad_bp = TapRuleset {
        breakpoints: vec![TapBreakpointRule {
            id: "bp-1".into(),
            pattern: "/[unclosed/".into(),
            stage: "request".into(),
            enabled: true,
        }],
        ..TapRuleset::default()
    };
    assert_eq!(
        super::rules::validate_ruleset(&bad_bp).unwrap_err().code,
        ErrorCode::InvalidInput
    );

    // Valid Whistle rules matching verge-tapd continue to pass.
    let good = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g-good".into(),
            name: "Good".into(),
            enabled: true,
            source: concat!(
                "/^https:\\/\\/api\\.example\\.com\\/v[0-9]+/i resHeaders://x-ok=1\n",
                "*.example.com/v1 http://127.0.0.1:8080/new\n",
                "/case proxy://127.0.0.1:7890\n",
                "/mock file:///mock/sample.json\n",
            )
            .into(),
        }],
        ..TapRuleset::default()
    };
    super::rules::validate_ruleset(&good).expect("valid Whistle rules should pass");
}

#[test]
fn save_tap_rules_locked_rolls_back_live_sidecar_if_atomic_rename_fails() {
    use super::{TapRuleGroup, TapRuleset};

    let data_dir = temp_test_dir("live-dual-write-rollback");
    let config_dir = tap_config_dir(&data_dir);
    let previous = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g-prev".into(),
            name: "Prev".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-prev=1".into(),
        }],
        ..TapRuleset::default()
    };
    super::rules::write_offline_rules(&config_dir, &previous).unwrap();

    let next_ruleset = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g-next".into(),
            name: "Next".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-next=2".into(),
        }],
        ..TapRuleset::default()
    };

    // Simulate a live sidecar that accepts the initial PUT, then swaps config/tap/rules.json
    // into a directory before returning 200 so the post-PUT atomic rename fails, triggering
    // a best-effort rollback PUT with `previous`.
    let rules_path_for_server = tap_config_rules_path(&data_dir);
    let next_body = serde_json::to_string(&next_ruleset).unwrap();
    let prev_body = serde_json::to_string(&previous).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let api_addr = listener.local_addr().unwrap().to_string();
    let token = "rollback-test-token-123456".to_owned();

    let server = thread::spawn(move || {
        let mut received_bodies = Vec::new();
        for attempt in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(request_line.starts_with("PUT /api/rules "));
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            received_bodies.push(serde_json::from_slice::<TapRuleset>(&body).unwrap());

            if attempt == 0 {
                // Force the upcoming fs::rename(..., rules.json) to fail with EISDIR.
                let _ = fs::remove_file(&rules_path_for_server);
                fs::create_dir(&rules_path_for_server).unwrap();
            }

            let resp_body = if attempt == 0 { &next_body } else { &prev_body };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(response.as_bytes()).unwrap();
            let _ = stream.flush();
        }
        received_bodies
    });

    let err =
        super::rules::save_tap_rules_locked(&config_dir, Some((&api_addr, &token)), &next_ruleset)
            .expect_err("atomic rename failure must return StorageFailed");
    assert_eq!(err.code, ErrorCode::StorageFailed);

    let received = server.join().unwrap();
    assert_eq!(
        received.len(),
        2,
        "must issue rollback PUT after rename failure"
    );
    assert_eq!(received[0], next_ruleset);
    assert_eq!(received[1], previous);

    let _ = fs::remove_dir_all(data_dir);
}
