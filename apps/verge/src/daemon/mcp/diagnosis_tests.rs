use super::{
    TAP_PAGINATION_REQUIRES_UPDATE_MSG, TAP_WAIT_REQUIRES_UPDATE_MSG, inspect_tap_flow,
    mcp_tap_status, sanitize_tap_mcp_error, wait_tap_events,
};
use crate::domain::ErrorCode;
use crate::mcp::backend::{TapInspectFlowArgs, TapWaitArgs};
use crate::tap::{
    TapCaptureConfig, TapDiagnosticsCapability, client::TapClient, sidecar::TapdProcess,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};

fn spawn_synthetic_tapd(
    responses: Vec<(u16, String)>,
) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(&conn);
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            requests.push(request_line.trim().to_owned());
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
            if content_length > 0 {
                let mut req_body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut req_body);
            }
            let reason = match status {
                200 => "OK",
                404 => "Not Found",
                _ => "Error",
            };
            let reply = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            conn.write_all(reply.as_bytes()).unwrap();
        }
        requests
    });
    (addr, handle)
}

#[test]
fn synthetic_tap_status_and_legacy_hints_follow_actual_status_diagnostics() {
    let query = |addr: &str| {
        let status = TapClient::new(addr, "test-token")
            .unwrap()
            .status()
            .unwrap();
        mcp_tap_status(
            crate::tap::TapSessionStatus {
                version: Some("0.1.0".into()),
                ..Default::default()
            },
            Some(status),
        )
    };
    // 1. Legacy 0.1.0 (status JSON omits `diagnostics`, deserializing to false)
    let legacy_status_json = r#"{"running":true,"paused":false,"capture_count":2,"commit_seq":5,"proxy_addr":"127.0.0.1:8889"}"#.to_owned();
    let (legacy_addr, legacy_server) = spawn_synthetic_tapd(vec![
        (200, legacy_status_json.clone()),
        (200, legacy_status_json.clone()),
        (404, r#"{"error":"not found"}"#.into()),
        (200, legacy_status_json),
    ]);

    let legacy_out = query(&legacy_addr);
    assert_eq!(legacy_out.core_version.as_deref(), Some("0.1.0"));
    assert_eq!(
        legacy_out.diagnostics_capability,
        TapDiagnosticsCapability::Legacy
    );
    let hint = legacy_out
        .compatibility_hint
        .as_deref()
        .expect("legacy status must include compatibility hint");
    assert!(hint.contains("diagnostics"));
    assert!(hint.contains("pagination"));
    assert!(hint.contains("waiting"));

    // Paginated inspect against legacy tapd keeps the explicit upgrade error after sanitization.
    let client = TapClient::new(&legacy_addr, "test-token").unwrap();
    let mut paged_args = TapInspectFlowArgs {
        id: 1,
        include_request_body: true,
        request_body_offset: 64,
        ..Default::default()
    };
    paged_args.normalize().unwrap();
    let inspect_err = sanitize_tap_mcp_error(inspect_tap_flow(&client, &paged_args).unwrap_err());
    assert_eq!(inspect_err.code, ErrorCode::InvalidInput);
    assert_eq!(inspect_err.message, TAP_PAGINATION_REQUIRES_UPDATE_MSG);

    // Waiting against legacy tapd (/api/wait -> 404, /api/status -> diagnostics=false) explains upgrade requirement.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let wait_err = rt
        .block_on(wait_tap_events(
            &legacy_addr,
            "test-token",
            &TapWaitArgs {
                flow_id: Some(1),
                timeout_ms: Some(100),
                ..Default::default()
            },
        ))
        .unwrap_err();
    assert_eq!(wait_err.code, ErrorCode::CoreUnavailable);
    assert_eq!(wait_err.message, TAP_WAIT_REQUIRES_UPDATE_MSG);
    let legacy_reqs = legacy_server.join().unwrap();
    assert_eq!(legacy_reqs.len(), 4);

    // 2. Modern 0.1.0 (status JSON sets `diagnostics: true`)
    let modern_status_json = r#"{"running":true,"paused":false,"diagnostics":true,"capture_count":3,"commit_seq":7,"proxy_addr":"127.0.0.1:8890"}"#.to_owned();
    let (modern_addr, modern_server) = spawn_synthetic_tapd(vec![
        (200, modern_status_json.clone()),
        (404, r#"{"error":"flow not found"}"#.into()),
        (200, modern_status_json),
    ]);

    let modern_out = query(&modern_addr);
    assert_eq!(modern_out.core_version.as_deref(), Some("0.1.0"));
    assert_eq!(
        modern_out.diagnostics_capability,
        TapDiagnosticsCapability::Supported
    );
    assert!(modern_out.compatibility_hint.is_none());

    // Waiting for a missing flow on modern tapd returns NotFound, not an upgrade hint.
    let missing_flow_err = rt
        .block_on(wait_tap_events(
            &modern_addr,
            "test-token",
            &TapWaitArgs {
                flow_id: Some(999),
                timeout_ms: Some(100),
                ..Default::default()
            },
        ))
        .unwrap_err();
    assert_eq!(missing_flow_err.code, ErrorCode::NotFound);
    assert_eq!(missing_flow_err.message, "MitM captured flow not found");
    let modern_reqs = modern_server.join().unwrap();
    assert_eq!(modern_reqs.len(), 3);
}

#[test]
#[ignore = "requires a diagnostics-enabled VERGE_TAPD_PATH"]
fn live_tap_diagnosis() {
    let binary = std::path::PathBuf::from(std::env::var_os("VERGE_TAPD_PATH").unwrap());
    let dir = std::env::temp_dir().join(format!(
        "verge-diagnosis-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut process = TapdProcess::spawn(
        &binary,
        &dir,
        origin.local_addr().unwrap().port(),
        &TapCaptureConfig::default(),
    )
    .unwrap();
    let ready = process.ready().clone();
    let client = TapClient::new(&ready.api_addr, &ready.ui_token).unwrap();
    assert!(client.status().unwrap().diagnostics);
    let (release, hold) = mpsc::channel();
    let input = r#"{"business":"selected","token":"hidden-key"}"#;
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
        let mut body = vec![0; input.len()];
        reader.read_exact(&mut body).unwrap();
        assert_eq!(body, input.as_bytes());
        conn.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/event-stream\r\n\r\n: connected\n\ndata: reply-only\n\n").unwrap();
        hold.recv_timeout(Duration::from_secs(8)).unwrap();
    });
    let mut socket = TcpStream::connect(&ready.proxy_addr).unwrap();
    write!(socket,"POST http://127.0.0.1:12345/private?note=query-only HTTP/1.1\r\nHost: 127.0.0.1:12345\r\nConnection: close\r\nX-Demo: header-only\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{input}",input.len()).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let wait = |args: TapWaitArgs| {
        rt.block_on(wait_tap_events(&ready.api_addr, &ready.ui_token, &args))
            .unwrap()
    };
    let page = wait(TapWaitArgs {
        after_seq: Some(0),
        timeout_ms: Some(3000),
        ..Default::default()
    });
    let id = page.events[0].id;
    let list = client.list_flow_metadata(&Default::default()).unwrap();
    assert_eq!(list.flows[0].id, id);
    assert!(list.flows[0].path.is_empty());
    let single: crate::mcp::backend::McpTapFlowSummary = client.get_flow_metadata(id).unwrap();
    assert!(single.upstream_protocol.is_some());
    assert_eq!(single.id, id);
    let live = wait(TapWaitArgs {
        flow_id: Some(id),
        until: Some("first_sse_event".into()),
        timeout_ms: Some(3000),
        ..Default::default()
    });
    let snapshot = live.flow_snapshot.as_ref().unwrap();
    assert_eq!(snapshot.diagnostics.capture_active, Some(true));
    assert_eq!(
        snapshot
            .diagnostics
            .stream_progress
            .as_ref()
            .unwrap()
            .sse_comment_count,
        1
    );
    assert!(
        snapshot
            .diagnostics
            .timing
            .as_ref()
            .unwrap()
            .first_body_byte_ms
            .is_some()
    );
    let mut args = TapInspectFlowArgs {
        id,
        ..Default::default()
    };
    args.normalize().unwrap();
    let metadata = inspect_tap_flow(&client, &args).unwrap();
    assert!(metadata.available.is_some() && metadata.sections.is_empty());
    for value in [
        serde_json::to_string(&metadata).unwrap(),
        serde_json::to_string(&live).unwrap(),
    ] {
        for secret in [
            "private",
            "reply-only",
            "header-only",
            "query-only",
            "selected",
            "hidden-key",
        ] {
            assert!(!value.contains(secret))
        }
    }
    args.include_request_body = true;
    args.max_body_bytes = 8;
    let mut text = String::new();
    loop {
        let output = inspect_tap_flow(&client, &args).unwrap();
        assert_eq!(output.sections.len(), 1);
        assert!(
            output.response_body.is_none()
                && output.sse_events.is_empty()
                && output.query.is_none()
                && output.request_headers.is_empty()
                && output.path.is_empty()
        );
        text.push_str(&output.request_body.unwrap().text.unwrap());
        let Some(offset) = output.sections["request_body"].next_offset else {
            break;
        };
        assert!(offset as usize > args.request_body_offset);
        args.request_body_offset = offset as usize;
    }
    assert!(text.contains("selected") && !text.contains("hidden-key"));
    let sse = inspect_tap_flow(
        &client,
        &TapInspectFlowArgs {
            id,
            include_sse: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(sse.sse_events[0].data, "reply-only");
    assert!(sse.request_body.is_none());
    let mut done = TapWaitArgs {
        flow_id: Some(id),
        until: Some("completed".into()),
        timeout_ms: Some(20),
        ..Default::default()
    };
    assert!(wait(done.clone()).timed_out);
    release.send(()).unwrap();
    upstream.join().unwrap();
    done.timeout_ms = Some(3000);
    // Compare the final GUI detail and both metadata-only MCP paths after the
    // same committed update. Do not compare racing snapshots of an open stream.
    let completed = wait(done).flow_snapshot.unwrap();
    assert_eq!(completed.diagnostics.capture_active, Some(false));
    let detail = client.get_flow(id).unwrap();
    let inspect = inspect_tap_flow(
        &client,
        &TapInspectFlowArgs {
            id,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(detail.summary.commit_seq, completed.commit_seq);
    assert_eq!(detail.summary.diagnostics, completed.diagnostics);
    assert_eq!(detail.summary.diagnostics, inspect.diagnostics);
    let timing = detail.summary.diagnostics.timing.unwrap();
    assert_eq!(timing.transport_mode.as_deref(), Some("upstream_proxy"));
    assert!(timing.upstream_headers_at_ms.is_some());
    assert!(timing.first_downstream_write_at_ms.is_some());
    assert!(timing.body_end_ms.is_some());
    assert_eq!(timing.end_reason.as_deref(), Some("completed"));
    process.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}
