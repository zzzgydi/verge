use std::collections::BTreeMap;

use super::{
    FlowKindFilter, ca_trust_badge_key, filter_flows, format_body_for_display, format_duration_ms,
    format_headers_for_edit, format_line_list, parse_header_lines, parse_line_list,
    validate_storage_mb,
};
use crate::tap::{TapFlowSummary, TapRuleHit};

fn sample_flow(
    id: i64,
    method: &str,
    host: &str,
    path: &str,
    status: i32,
    content_type: &str,
) -> TapFlowSummary {
    TapFlowSummary {
        id,
        commit_seq: id,
        method: method.to_owned(),
        scheme: "https".to_owned(),
        host: host.to_owned(),
        path: path.to_owned(),
        status,
        protocol: "HTTP/2".to_owned(),
        content_type: content_type.to_owned(),
        req_size: 128,
        res_size: 1024,
        duration_ms: 42,
        is_websocket: false,
        ws_frame_count: 0,
        is_sse: false,
        sse_event_count: 0,
        matched_rules: Vec::new(),
        created_at: "2026-12-25T08:00:00Z".to_owned(),
    }
}

#[test]
fn parse_and_format_line_lists_trim_dedup_and_skip_blanks() {
    let raw = "  api.openai.com \r\n\n*.example.com\n  \napi.openai.com\nGoogle Chrome\n";
    let parsed = parse_line_list(raw);
    assert_eq!(
        parsed,
        vec![
            "api.openai.com".to_owned(),
            "*.example.com".to_owned(),
            "Google Chrome".to_owned(),
        ]
    );
    assert_eq!(
        format_line_list(&parsed),
        "api.openai.com\n*.example.com\nGoogle Chrome"
    );
    assert!(parse_line_list("   \n\r\n  ").is_empty());
}

#[test]
fn filter_flows_handles_all_kinds_and_case_insensitive_keywords() {
    let mut sse = sample_flow(
        1,
        "POST",
        "api.openai.com",
        "/v1/responses",
        200,
        "text/event-stream",
    );
    sse.is_sse = true;
    sse.sse_event_count = 12;

    let mut ws = sample_flow(2, "GET", "realtime.github.com", "/ws/events", 101, "");
    ws.is_websocket = true;
    ws.ws_frame_count = 5;

    let mut rewritten = sample_flow(
        3,
        "GET",
        "app.verge.dev",
        "/api/config",
        200,
        "application/json",
    );
    rewritten.matched_rules.push(TapRuleHit {
        group: "MockGroup".to_owned(),
        action: "resBody://...".to_owned(),
        line: Some(3),
    });

    let err = sample_flow(
        4,
        "POST",
        "pay.example.dev",
        "/v2/checkout",
        502,
        "application/json",
    );

    let html = sample_flow(5, "GET", "example.com", "/index.html", 200, "text/html");

    let all = vec![sse, ws, rewritten, err, html];

    assert_eq!(filter_flows(&all, FlowKindFilter::All, "").len(), 5);
    let api_ids: Vec<i64> = filter_flows(&all, FlowKindFilter::Api, "")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(api_ids, vec![1, 3, 4]);

    let sse_ids: Vec<i64> = filter_flows(&all, FlowKindFilter::Sse, "")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(sse_ids, vec![1]);

    let ws_ids: Vec<i64> = filter_flows(&all, FlowKindFilter::Ws, "")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(ws_ids, vec![2]);

    let err_ids: Vec<i64> = filter_flows(&all, FlowKindFilter::Error, "")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(err_ids, vec![4]);

    let matched_ids: Vec<i64> = filter_flows(&all, FlowKindFilter::Matched, "")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(matched_ids, vec![3]);

    // Keyword searches host, path, status, method, and matched rule group.
    assert_eq!(filter_flows(&all, FlowKindFilter::All, "OPENAI").len(), 1);
    assert_eq!(filter_flows(&all, FlowKindFilter::All, "502").len(), 1);
    assert_eq!(
        filter_flows(&all, FlowKindFilter::All, "mockgroup").len(),
        1
    );
    assert_eq!(
        filter_flows(&all, FlowKindFilter::Error, "checkout").len(),
        1
    );
    assert!(filter_flows(&all, FlowKindFilter::Ws, "openai").is_empty());
}

#[test]
fn format_body_for_display_pretty_prints_json_and_falls_back_gracefully() {
    let json = r#"{"ok":true,"items":[1,2]}"#;
    let pretty = format_body_for_display(json, "application/json; charset=utf-8");
    assert!(pretty.contains('\n'));
    assert!(pretty.contains("  \"ok\": true"));

    // Auto-detect JSON even without JSON content-type.
    let auto_pretty = format_body_for_display(r#"{"a":1}"#, "text/plain");
    assert_eq!(auto_pretty, "{\n  \"a\": 1\n}");

    // Invalid JSON falls back to raw content untouched.
    let invalid = "{not valid json";
    assert_eq!(
        format_body_for_display(invalid, "application/json"),
        invalid
    );

    // Plain text and empty bodies remain clean.
    assert_eq!(
        format_body_for_display("hello world", "text/plain"),
        "hello world"
    );
    assert_eq!(format_body_for_display("   ", "application/json"), "");
}

#[test]
fn header_lines_roundtrip_and_ignore_invalid_lines() {
    let raw = "X-Test: alpha\nInvalidLineWithoutColon\nAccept: application/json\nX-Test: beta\n: empty-name\n";
    let parsed = parse_header_lines(raw);
    let mut expected = BTreeMap::new();
    expected.insert("Accept".to_owned(), vec!["application/json".to_owned()]);
    expected.insert(
        "X-Test".to_owned(),
        vec!["alpha".to_owned(), "beta".to_owned()],
    );
    assert_eq!(parsed, expected);
    assert_eq!(
        format_headers_for_edit(&parsed),
        "Accept: application/json\nX-Test: alpha\nX-Test: beta"
    );
}

#[test]
fn duration_and_storage_limit_helpers_handle_boundaries() {
    assert_eq!(format_duration_ms(0), "<1 ms");
    assert_eq!(format_duration_ms(46), "46 ms");
    assert_eq!(format_duration_ms(1_820), "1.82 s");

    assert_eq!(validate_storage_mb("15"), None);
    assert_eq!(validate_storage_mb("16"), Some(16));
    assert_eq!(validate_storage_mb(" 256 "), Some(256));
    assert_eq!(validate_storage_mb("10240"), Some(10_240));
    assert_eq!(validate_storage_mb("10241"), None);
    assert_eq!(validate_storage_mb("abc"), None);
}

#[test]
fn ca_trust_badge_key_distinguishes_first_run_from_unknown() {
    assert_eq!(ca_trust_badge_key(Some(true), None), "mitm.cert.trusted");
    assert_eq!(ca_trust_badge_key(Some(false), None), "mitm.cert.untrusted");
    assert_eq!(ca_trust_badge_key(None, None), "mitm.ca.auto_generate");
    assert_eq!(
        ca_trust_badge_key(None, Some("/nonexistent/verge-tap/ca-cert.pem")),
        "mitm.ca.auto_generate"
    );

    let temp_cert = std::env::temp_dir().join(format!(
        "verge-mitm-ca-badge-test-{}.pem",
        std::process::id()
    ));
    std::fs::write(&temp_cert, b"stub").unwrap();
    assert_eq!(
        ca_trust_badge_key(None, temp_cert.to_str()),
        "mitm.cert.unknown"
    );
    let _ = std::fs::remove_file(temp_cert);
}
