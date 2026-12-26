use super::{inspect_tap_flow, wait_tap_events};
use crate::mcp::backend::{TapInspectFlowArgs, TapWaitArgs};
use crate::tap::{TapCaptureConfig, client::TapClient, sidecar::TapdProcess};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};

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
    assert_eq!(
        wait(done).flow_snapshot.unwrap().diagnostics.capture_active,
        Some(false)
    );
    process.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}
