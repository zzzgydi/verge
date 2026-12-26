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
        TAPD_BINARY_NAME, TapdProcess, allocate_loopback_port, resolve_dev_sibling_tapd,
        resolve_tapd_binary,
    },
    types::{
        TapCaptureConfig, TapComposeRequest, TapFlowFilter, TapFlowSummary, TapScopeMode,
        TapSettingsPatch, TapStreamEvent, TapUpstreamMode, merge_flows,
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
    let managed_bin = data_dir.join("bin").join(TAPD_BINARY_NAME);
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
