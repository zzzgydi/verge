use std::collections::BTreeMap;

use std::rc::Rc;

use super::{
    FlowKindFilter, InspectorTab, ca_trust_badge_key, filter_flows,
    flows::{
        BODY_PAGE_BYTES, BODY_PRETTY_PRINT_MAX_BYTES, BODY_PREVIEW_BYTES, BODY_PREVIEW_MAX_LINES,
        FlowColumn, FlowColumnVisibility, FlowMethodFilter, FlowSort, FlowSortColumn,
        FlowSortDirection, FlowStatusFilter, FlowsRevision, FlowsUiState, MITM_UI_PREFS_FILENAME,
        MitmUiPrefs, SPLIT_RATIO_DEFAULT, SPLIT_RATIO_MAX, SPLIT_RATIO_MIN, build_body_preview,
        clamp_split_ratio, compute_body_page_ranges, filter_and_sort_indices,
        format_content_type_short, format_created_at_local, format_protocol_short,
        format_rules_badge, format_started_at, load_ui_prefs, prefs_file_path, save_ui_prefs,
        split_ratio_from_pointer, truncate_body_preview,
    },
    format_body_for_display, format_duration_ms, format_headers_for_edit, format_line_list,
    parse_header_lines, parse_line_list,
    routing::{
        BypassConflict, BypassConflictKind, TapDslRuleKind, append_target_domain,
        bypass_pattern_matches_domain, find_domain_bypass_conflicts, find_overridden_rule,
        format_tap_dsl_rules, remove_target_entry,
    },
    validate_storage_mb,
};
use crate::domain::{RuleEntry, TapCaptureConfig, TapScopeMode};
use crate::tap::{TAP_PROXY_NAME, TapFlowSummary, TapRuleHit, TapUpstreamMode};

pub(super) fn sample_flow(
    id: i64,
    method: &str,
    host: &str,
    path: &str,
    status: i32,
    content_type: &str,
) -> TapFlowSummary {
    TapFlowSummary {
        diagnostics: Default::default(),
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

#[test]
fn format_tap_dsl_rules_targeted_loopback_and_direct() {
    let empty = TapCaptureConfig::default();
    assert!(format_tap_dsl_rules(&empty).is_empty());

    let loopback = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        upstream_mode: TapUpstreamMode::MihomoLoopback,
        domains: vec![
            "api.example.net".into(),
            "*.example.com".into(),
            ".internal.dev".into(),
        ],
        processes: vec!["curl".into()],
        bypass_hosts: vec![],
        block_quic: true,
        clear_on_start: true,
        storage_mb: 256,
    };
    let lines: Vec<String> = format_tap_dsl_rules(&loopback)
        .into_iter()
        .map(|rule| rule.display_line())
        .collect();
    assert_eq!(
        lines,
        vec![
            "UDP :443  ->  REJECT  [QUIC fallback]",
            "DOMAIN api.example.net  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "DOMAIN-SUFFIX example.com  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "DOMAIN-SUFFIX internal.dev  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "PROCESS curl  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
        ]
    );

    let direct = TapCaptureConfig {
        upstream_mode: TapUpstreamMode::Direct,
        block_quic: false,
        ..loopback
    };
    let direct_lines: Vec<String> = format_tap_dsl_rules(&direct)
        .into_iter()
        .map(|rule| rule.display_line())
        .collect();
    assert_eq!(
        direct_lines,
        vec![
            "IN-NAME verge-tap-return  ->  DIRECT  [loop-safe direct]",
            "DOMAIN api.example.net  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "DOMAIN-SUFFIX example.com  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "DOMAIN-SUFFIX internal.dev  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
            "PROCESS curl  ->  Verge-Tap  [!IN-NAME(verge-tap-return)]",
        ]
    );
}

#[test]
fn format_tap_dsl_rules_all_http_with_and_without_bypass() {
    let with_bypass = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        upstream_mode: TapUpstreamMode::MihomoLoopback,
        bypass_hosts: vec!["*.apple.com".into()],
        block_quic: true,
        ..TapCaptureConfig::default()
    };
    let lines: Vec<String> = format_tap_dsl_rules(&with_bypass)
        .into_iter()
        .map(|rule| rule.display_line())
        .collect();
    assert_eq!(
        lines,
        vec![
            "UDP :443  ->  REJECT  [QUIC fallback]",
            "TCP :443,:8443  ->  Verge-Tap  [!IN-NAME(verge-tap-return), !loopback, !bypass]",
        ]
    );

    let direct_no_bypass = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        upstream_mode: TapUpstreamMode::Direct,
        bypass_hosts: vec![],
        block_quic: false,
        ..TapCaptureConfig::default()
    };
    let direct_lines: Vec<String> = format_tap_dsl_rules(&direct_no_bypass)
        .into_iter()
        .map(|rule| rule.display_line())
        .collect();
    assert_eq!(
        direct_lines,
        vec![
            "IN-NAME verge-tap-return  ->  DIRECT  [loop-safe direct]",
            "TCP :443,:8443  ->  Verge-Tap  [!IN-NAME(verge-tap-return), !loopback]",
        ]
    );
}

#[test]
fn find_overridden_rule_detects_domain_keyword_and_process_conflicts() {
    let existing_rules = vec![
        RuleEntry {
            kind: "AND".into(),
            payload: "((NOT,((IN-NAME,verge-tap-return))),(DOMAIN,shop.example.com))".into(),
            proxy: TAP_PROXY_NAME.into(),
            size: 0,
        },
        RuleEntry {
            kind: "DOMAIN-SUFFIX".into(),
            payload: "example.com".into(),
            proxy: "内网处理".into(),
            size: 0,
        },
        RuleEntry {
            kind: "DOMAIN-KEYWORD".into(),
            payload: "openai".into(),
            proxy: "AI-Proxy".into(),
            size: 0,
        },
        RuleEntry {
            kind: "PROCESS-NAME".into(),
            payload: "curl".into(),
            proxy: "DIRECT".into(),
            size: 0,
        },
        RuleEntry {
            kind: "MATCH".into(),
            payload: String::new(),
            proxy: "Auto".into(),
            size: 0,
        },
    ];

    let config = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        domains: vec![
            "shop.example.com".into(),
            "api.openai.com".into(),
            "unmatched.example.org".into(),
        ],
        processes: vec!["curl".into()],
        block_quic: false,
        ..TapCaptureConfig::default()
    };
    let rules = format_tap_dsl_rules(&config);
    assert_eq!(rules.len(), 4);

    assert_eq!(
        find_overridden_rule(&rules[0], &existing_rules)
            .unwrap()
            .display_summary(),
        "DOMAIN-SUFFIX example.com -> 内网处理"
    );
    assert_eq!(
        find_overridden_rule(&rules[1], &existing_rules)
            .unwrap()
            .display_summary(),
        "DOMAIN-KEYWORD openai -> AI-Proxy"
    );
    assert_eq!(find_overridden_rule(&rules[2], &existing_rules), None);
    assert_eq!(
        find_overridden_rule(&rules[3], &existing_rules)
            .unwrap()
            .display_summary(),
        "PROCESS-NAME curl -> DIRECT"
    );
}

#[test]
fn append_and_remove_target_helpers_validate_dedup_and_clean() {
    let base = TapCaptureConfig {
        domains: vec!["api.openai.com".into()],
        processes: vec!["curl".into()],
        ..TapCaptureConfig::default()
    };

    assert_eq!(append_target_domain(&base, "   ").unwrap(), None);
    assert_eq!(append_target_domain(&base, "api.openai.com").unwrap(), None);
    assert!(append_target_domain(&base, "bad,domain").is_err());

    let added = append_target_domain(&base, "  shop.example.com  ")
        .unwrap()
        .unwrap();
    assert_eq!(
        added.domains,
        vec!["api.openai.com".to_owned(), "shop.example.com".to_owned()]
    );

    let after_domain_rm = remove_target_entry(&added, TapDslRuleKind::Domain, "api.openai.com");
    assert_eq!(after_domain_rm.domains, vec!["shop.example.com".to_owned()]);
    assert_eq!(after_domain_rm.processes, vec!["curl".to_owned()]);

    let after_proc_rm = remove_target_entry(&after_domain_rm, TapDslRuleKind::Process, "curl");
    assert!(after_proc_rm.processes.is_empty());
    assert_eq!(after_proc_rm.domains, vec!["shop.example.com".to_owned()]);
}

#[gpui_kit::test]
fn mitm_stopped_empty_state_is_optically_centered_and_scroll_safe_on_short_windows(
    cx: &mut gpui_kit::TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    use gpui_kit::{AppContext as _, component::Root, px, size};

    use crate::{ui::Page, view::MainView};

    cx.update(gpui_kit::init);
    let (tx, _rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Mitm;
            v.state.tap_status.running = false;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let scroll = cx.debug_bounds("mitm-idle-scroll").unwrap();
    let content = cx.debug_bounds("mitm-idle-content").unwrap();
    let top_gap = content.top() - scroll.top();
    let bottom_gap = scroll.bottom() - content.bottom();
    assert!(
        top_gap > px(60.),
        "stopped empty state should be vertically centered rather than pinned to the top: top_gap={top_gap:?}, bottom_gap={bottom_gap:?}"
    );
    assert!(
        bottom_gap > top_gap,
        "stopped empty state should sit slightly above geometric center for optical balance: top_gap={top_gap:?}, bottom_gap={bottom_gap:?}"
    );

    // On short windows, content must remain reachable from the top of the scroll container without top clipping.
    cx.simulate_resize(size(px(960.), px(360.)));
    cx.run_until_parked();
    let short_scroll = cx.debug_bounds("mitm-idle-scroll").unwrap();
    let short_content = cx.debug_bounds("mitm-idle-content").unwrap();
    assert!(
        short_content.top() >= short_scroll.top(),
        "short viewport must not clip the top of stopped empty state: content={short_content:?}, scroll={short_scroll:?}"
    );
}

#[test]
fn flows_method_and_status_filters_cycle_and_match_correctly() {
    let mut method = FlowMethodFilter::All;
    let mut method_cycle = Vec::new();
    for _ in 0..7 {
        method = method.next();
        method_cycle.push(method);
    }
    assert_eq!(
        method_cycle,
        vec![
            FlowMethodFilter::Get,
            FlowMethodFilter::Post,
            FlowMethodFilter::Put,
            FlowMethodFilter::Delete,
            FlowMethodFilter::Patch,
            FlowMethodFilter::Ws,
            FlowMethodFilter::All,
        ]
    );

    let mut status = FlowStatusFilter::All;
    let mut status_cycle = Vec::new();
    for _ in 0..6 {
        status = status.next();
        status_cycle.push(status);
    }
    assert_eq!(
        status_cycle,
        vec![
            FlowStatusFilter::S2xx,
            FlowStatusFilter::S3xx,
            FlowStatusFilter::S4xx,
            FlowStatusFilter::S5xx,
            FlowStatusFilter::Pending,
            FlowStatusFilter::All,
        ]
    );

    let f_get_200 = sample_flow(
        1,
        "GET",
        "api.example.com",
        "/v1/items",
        200,
        "application/json",
    );
    let f_post_302 = sample_flow(2, "POST", "api.example.com", "/v1/login", 302, "text/plain");
    let f_put_404 = sample_flow(
        3,
        "PUT",
        "api.example.com",
        "/v1/items/9",
        404,
        "application/json",
    );
    let f_del_502 = sample_flow(
        4,
        "DELETE",
        "api.example.com",
        "/v1/items/9",
        502,
        "application/json",
    );
    let f_patch_pending = sample_flow(
        5,
        "PATCH",
        "api.example.com",
        "/v1/items/9",
        0,
        "application/json",
    );
    let mut f_ws = sample_flow(6, "GET", "ws.example.com", "/socket", 101, "");
    f_ws.is_websocket = true;
    f_ws.ws_frame_count = 3;

    let flows = vec![
        f_get_200,
        f_post_302,
        f_put_404,
        f_del_502,
        f_patch_pending,
        f_ws,
    ];

    let ids = |m: FlowMethodFilter, s: FlowStatusFilter| -> Vec<i64> {
        filter_and_sort_indices(&flows, FlowKindFilter::All, m, s, FlowSort::Default, "")
            .into_iter()
            .map(|ix| flows[ix].id)
            .collect()
    };

    assert_eq!(
        ids(FlowMethodFilter::Get, FlowStatusFilter::All),
        vec![6, 1]
    );
    assert_eq!(ids(FlowMethodFilter::Post, FlowStatusFilter::All), vec![2]);
    assert_eq!(ids(FlowMethodFilter::Put, FlowStatusFilter::All), vec![3]);
    assert_eq!(
        ids(FlowMethodFilter::Delete, FlowStatusFilter::All),
        vec![4]
    );
    assert_eq!(ids(FlowMethodFilter::Patch, FlowStatusFilter::All), vec![5]);
    assert_eq!(ids(FlowMethodFilter::Ws, FlowStatusFilter::All), vec![6]);

    assert_eq!(ids(FlowMethodFilter::All, FlowStatusFilter::S2xx), vec![1]);
    assert_eq!(ids(FlowMethodFilter::All, FlowStatusFilter::S3xx), vec![2]);
    assert_eq!(ids(FlowMethodFilter::All, FlowStatusFilter::S4xx), vec![3]);
    assert_eq!(ids(FlowMethodFilter::All, FlowStatusFilter::S5xx), vec![4]);
    assert_eq!(
        ids(FlowMethodFilter::All, FlowStatusFilter::Pending),
        vec![5]
    );

    let mut ui = FlowsUiState::default();
    assert!(!ui.has_extra_filter_or_sort());
    ui.cycle_method_filter();
    ui.cycle_status_filter();
    ui.toggle_sort(FlowSortColumn::Duration);
    assert!(ui.has_extra_filter_or_sort());
    ui.reset_filters_and_sort();
    assert!(!ui.has_extra_filter_or_sort());
    assert_eq!(ui.method_filter, FlowMethodFilter::All);
    assert_eq!(ui.status_filter, FlowStatusFilter::All);
    assert_eq!(ui.sort, FlowSort::Default);
}

#[test]
fn flows_column_sorting_toggles_desc_asc_default_and_caches_indices() {
    let mut sort = FlowSort::Default;
    sort = sort.toggle(FlowSortColumn::Duration);
    assert_eq!(
        sort,
        FlowSort::By {
            column: FlowSortColumn::Duration,
            direction: FlowSortDirection::Desc,
        }
    );
    sort = sort.toggle(FlowSortColumn::Duration);
    assert_eq!(
        sort,
        FlowSort::By {
            column: FlowSortColumn::Duration,
            direction: FlowSortDirection::Asc,
        }
    );
    sort = sort.toggle(FlowSortColumn::Duration);
    assert_eq!(sort, FlowSort::Default);

    // Switching to another column starts at Desc immediately.
    let size_desc = FlowSort::By {
        column: FlowSortColumn::Duration,
        direction: FlowSortDirection::Asc,
    }
    .toggle(FlowSortColumn::Size);
    assert_eq!(
        size_desc,
        FlowSort::By {
            column: FlowSortColumn::Size,
            direction: FlowSortDirection::Desc,
        }
    );

    let mut f1 = sample_flow(10, "GET", "a.dev", "/1", 200, "application/json");
    f1.duration_ms = 50;
    f1.res_size = 500;
    let mut f2 = sample_flow(20, "GET", "a.dev", "/2", 500, "application/json");
    f2.duration_ms = 180;
    f2.res_size = 100;
    let mut f3 = sample_flow(30, "GET", "a.dev", "/3", 200, "application/json");
    f3.duration_ms = 50;
    f3.res_size = 9_000;
    let flows = vec![f1, f2, f3];

    let sorted_ids = |s: FlowSort| -> Vec<i64> {
        filter_and_sort_indices(
            &flows,
            FlowKindFilter::All,
            FlowMethodFilter::All,
            FlowStatusFilter::All,
            s,
            "",
        )
        .into_iter()
        .map(|ix| flows[ix].id)
        .collect()
    };

    // Default: newest-first by id.
    assert_eq!(sorted_ids(FlowSort::Default), vec![30, 20, 10]);

    // Duration Desc/Asc with newest-first id tie-breaker on equal 50 ms rows.
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Duration,
            direction: FlowSortDirection::Desc,
        }),
        vec![20, 30, 10]
    );
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Duration,
            direction: FlowSortDirection::Asc,
        }),
        vec![30, 10, 20]
    );

    // Size Desc/Asc.
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Size,
            direction: FlowSortDirection::Desc,
        }),
        vec![30, 10, 20]
    );
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Size,
            direction: FlowSortDirection::Asc,
        }),
        vec![20, 10, 30]
    );

    // Status Desc/Asc with id tie-breaker on equal 200 rows.
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Status,
            direction: FlowSortDirection::Desc,
        }),
        vec![20, 30, 10]
    );
    assert_eq!(
        sorted_ids(FlowSort::By {
            column: FlowSortColumn::Status,
            direction: FlowSortDirection::Asc,
        }),
        vec![30, 10, 20]
    );

    // Cache hit returns the exact same Rc allocation on unchanged revision/filter/sort/query.
    let mut ui = FlowsUiState::default();
    let rev = FlowsRevision {
        last_commit_seq: 30,
        flow_count: flows.len(),
        first_id: Some(10),
        last_id: Some(30),
        session_gen: 1,
    };
    let first = ui.sync_filtered_indices(&flows, rev, FlowKindFilter::All, "");
    let second = ui.sync_filtered_indices(&flows, rev, FlowKindFilter::All, "");
    assert!(Rc::ptr_eq(&first, &second));

    ui.toggle_sort(FlowSortColumn::Size);
    let third = ui.sync_filtered_indices(&flows, rev, FlowKindFilter::All, "");
    assert!(!Rc::ptr_eq(&first, &third));
    let third_ids: Vec<i64> = third.iter().map(|&ix| flows[ix].id).collect();
    assert_eq!(third_ids, vec![30, 10, 20]);
}

#[test]
fn body_preview_truncation_is_utf8_safe_and_skips_large_json_pretty_print() {
    // 1. CJK + 4-byte emoji truncation at 8 KiB must never split a UTF-8 scalar.
    let unit = "中🚀"; // 3 + 4 = 7 bytes per repetition (8192 is not divisible by 7).
    let huge_utf8 = unit.repeat(2_000);
    assert!(huge_utf8.len() > BODY_PREVIEW_BYTES);
    let utf8_res = build_body_preview(&huge_utf8, "text/plain");
    assert!(utf8_res.truncated);
    assert!(!utf8_res.truncated_by_lines);
    assert!(utf8_res.preview_bytes <= BODY_PREVIEW_BYTES);
    assert!(utf8_res.preview_bytes > BODY_PREVIEW_BYTES - 7);
    assert_eq!(utf8_res.preview.len(), utf8_res.preview_bytes);
    assert!(huge_utf8.starts_with(&utf8_res.preview));

    // 2. 120-line limit: exactly 120 lines stays intact; 121+ lines truncates at line 120.
    let exact_120 = (1..=BODY_PREVIEW_MAX_LINES)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let exact_res = truncate_body_preview(&exact_120, BODY_PREVIEW_BYTES, BODY_PREVIEW_MAX_LINES);
    assert!(!exact_res.2);
    assert!(!exact_res.3);
    assert_eq!(exact_res.0, exact_120);

    let lines_125 = (1..=125)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\r\n");
    let line_res = truncate_body_preview(&lines_125, BODY_PREVIEW_BYTES, BODY_PREVIEW_MAX_LINES);
    assert!(line_res.2);
    assert!(line_res.3);
    assert_eq!(line_res.0.lines().count(), BODY_PREVIEW_MAX_LINES);
    assert!(line_res.0.ends_with("line 120"));

    // 3. Small JSON (<= 64 KiB) is pretty-printed; large JSON (> 64 KiB) skips pretty-printing.
    let small_json = r#"{"ok":true,"count":3}"#;
    let small_res = build_body_preview(small_json, "application/json");
    assert!(small_res.pretty_printed);
    assert!(!small_res.pretty_print_skipped);
    assert!(!small_res.truncated);
    assert!(small_res.preview.contains('\n'));

    let mut large_json = String::with_capacity(BODY_PRETTY_PRINT_MAX_BYTES + 4_096);
    large_json.push_str(r#"{"payload":""#);
    large_json.push_str(&"a".repeat(BODY_PRETTY_PRINT_MAX_BYTES + 1_024));
    large_json.push_str(r#""}"#);
    assert!(large_json.len() > BODY_PRETTY_PRINT_MAX_BYTES);
    let large_res = build_body_preview(&large_json, "application/json");
    assert!(!large_res.pretty_printed);
    assert!(large_res.pretty_print_skipped);
    assert!(large_res.truncated);
    assert_eq!(large_res.formatted, large_json);
    assert_eq!(large_res.preview_bytes, BODY_PREVIEW_BYTES);

    // 4. Paginated 32 KiB slices cover the full body with valid UTF-8 boundaries.
    let paged_source = format!("{}\n", "数据🚀abcdef".repeat(60)).repeat(160);
    assert!(paged_source.len() > BODY_PAGE_BYTES * 2);
    let ranges = compute_body_page_ranges(&paged_source, BODY_PAGE_BYTES);
    assert!(ranges.len() >= 3);
    let mut reconstructed = String::with_capacity(paged_source.len());
    let mut cursor = 0usize;
    for range in &ranges {
        assert_eq!(range.start, cursor);
        assert!(range.end > range.start);
        assert!(range.len() <= BODY_PAGE_BYTES);
        reconstructed.push_str(&paged_source[range.clone()]);
        cursor = range.end;
    }
    assert_eq!(cursor, paged_source.len());
    assert_eq!(reconstructed, paged_source);
}

#[test]
fn flows_split_ratio_clamping_reset_and_full_width_toggle() {
    assert!((clamp_split_ratio(0.10) - SPLIT_RATIO_MIN).abs() < f32::EPSILON);
    assert!((clamp_split_ratio(0.95) - SPLIT_RATIO_MAX).abs() < f32::EPSILON);
    assert!((clamp_split_ratio(0.50) - 0.50).abs() < f32::EPSILON);
    assert!((clamp_split_ratio(f32::NAN) - SPLIT_RATIO_DEFAULT).abs() < f32::EPSILON);
    assert!((clamp_split_ratio(f32::INFINITY) - SPLIT_RATIO_DEFAULT).abs() < f32::EPSILON);

    assert_eq!(split_ratio_from_pointer(500.0, 100.0, 0.0), None);
    assert_eq!(split_ratio_from_pointer(500.0, 100.0, f32::NAN), None);
    assert!((split_ratio_from_pointer(600.0, 100.0, 1000.0).unwrap() - 0.50).abs() < f32::EPSILON);
    assert!(
        (split_ratio_from_pointer(50.0, 100.0, 1000.0).unwrap() - SPLIT_RATIO_MIN).abs()
            < f32::EPSILON
    );
    assert!(
        (split_ratio_from_pointer(1500.0, 100.0, 1000.0).unwrap() - SPLIT_RATIO_MAX).abs()
            < f32::EPSILON
    );

    let mut ui = FlowsUiState::default();
    assert!((ui.split_ratio - SPLIT_RATIO_DEFAULT).abs() < f32::EPSILON);
    assert!(!ui.inspector_expanded);

    ui.set_split_ratio(0.88);
    assert!((ui.split_ratio - SPLIT_RATIO_MAX).abs() < f32::EPSILON);
    ui.reset_split_ratio();
    assert!((ui.split_ratio - SPLIT_RATIO_DEFAULT).abs() < f32::EPSILON);

    ui.toggle_inspector_expanded();
    assert!(ui.inspector_expanded);
    ui.toggle_inspector_expanded();
    assert!(!ui.inspector_expanded);
    ui.set_inspector_expanded(true);
    assert!(ui.inspector_expanded);
}

#[test]
fn flow_column_visibility_defaults_toggle_reset_and_protects_core_address() {
    let mut cols = FlowColumnVisibility::default();
    assert!(cols.is_default());
    assert_eq!(cols.visible_count(), 5);

    // 5 default visible columns.
    assert!(cols.is_visible(FlowColumn::Method));
    assert!(cols.is_visible(FlowColumn::Status));
    assert!(cols.is_visible(FlowColumn::Address));
    assert!(cols.is_visible(FlowColumn::Duration));
    assert!(cols.is_visible(FlowColumn::Size));

    // 4 optional hidden-by-default columns.
    assert!(!cols.is_visible(FlowColumn::Protocol));
    assert!(!cols.is_visible(FlowColumn::ContentType));
    assert!(!cols.is_visible(FlowColumn::StartedAt));
    assert!(!cols.is_visible(FlowColumn::Rules));

    // Core Address column cannot be hidden via toggle or set_visible.
    assert!(FlowColumn::Address.is_core());
    assert!(FlowColumn::Address.fixed_width().is_none());
    cols.toggle(FlowColumn::Address);
    assert!(cols.is_visible(FlowColumn::Address));
    cols.set_visible(FlowColumn::Address, false);
    assert!(cols.is_visible(FlowColumn::Address));
    assert!(cols.is_default());

    // Toggleable list covers all 8 non-core columns.
    assert_eq!(FlowColumn::TOGGLEABLE.len(), 8);
    assert!(FlowColumn::TOGGLEABLE.iter().all(|col| !col.is_core()));
    assert!(
        FlowColumn::TOGGLEABLE
            .iter()
            .all(|col| col.fixed_width().is_some())
    );

    // Toggling optional columns on and default columns off updates visibility and default flag.
    cols.toggle(FlowColumn::Protocol);
    cols.toggle(FlowColumn::ContentType);
    cols.toggle(FlowColumn::StartedAt);
    cols.toggle(FlowColumn::Rules);
    assert_eq!(cols.visible_count(), 9);
    assert!(!cols.is_default());

    cols.toggle(FlowColumn::Method);
    cols.toggle(FlowColumn::Size);
    assert!(!cols.is_visible(FlowColumn::Method));
    assert!(!cols.is_visible(FlowColumn::Size));
    assert!(cols.is_visible(FlowColumn::Protocol));
    assert_eq!(cols.visible_count(), 7);

    // Reset restores exact defaults.
    cols.reset_default();
    assert!(cols.is_default());
    assert_eq!(cols, FlowColumnVisibility::default());
    assert_eq!(cols.visible_count(), 5);

    // FlowsUiState column helpers delegate cleanly.
    let mut ui = FlowsUiState::default();
    assert!(ui.columns.is_default());
    ui.toggle_column(FlowColumn::Rules);
    assert!(ui.columns.is_visible(FlowColumn::Rules));
    assert!(!ui.columns.is_default());
    ui.toggle_column(FlowColumn::Address);
    assert!(ui.columns.is_visible(FlowColumn::Address));
    ui.reset_columns();
    assert!(ui.columns.is_default());
}

#[test]
fn flow_column_formatters_handle_common_and_malformed_utf8_inputs() {
    // Content-Type short labels.
    assert_eq!(format_content_type_short("application/json"), "json");
    assert_eq!(
        format_content_type_short("application/json; charset=utf-8"),
        "json"
    );
    assert_eq!(
        format_content_type_short("application/problem+json; charset=UTF-8"),
        "json"
    );
    assert_eq!(format_content_type_short("application/javascript"), "js");
    assert_eq!(
        format_content_type_short("text/javascript; charset=utf-8"),
        "js"
    );
    assert_eq!(
        format_content_type_short("text/html; charset=UTF-8"),
        "html"
    );
    assert_eq!(format_content_type_short("text/css"), "css");
    assert_eq!(format_content_type_short("text/event-stream"), "sse");
    assert_eq!(format_content_type_short("text/plain"), "text");
    assert_eq!(format_content_type_short("image/png"), "img");
    assert_eq!(format_content_type_short("image/webp"), "img");
    assert_eq!(format_content_type_short("application/octet-stream"), "bin");
    assert_eq!(format_content_type_short("application/grpc+proto"), "grpc");
    assert_eq!(
        format_content_type_short("multipart/form-data; boundary=x"),
        "form"
    );
    // Empty, malformed, and multi-byte UTF-8 inputs stay safe.
    assert_eq!(format_content_type_short(""), "—");
    assert_eq!(format_content_type_short("   "), "—");
    assert_eq!(format_content_type_short("/"), "—");
    assert_eq!(format_content_type_short("application/"), "—");
    assert_eq!(format_content_type_short("/json"), "—");
    assert_eq!(format_content_type_short("中文🚀/类型"), "—");

    // StartedAt (HH:MM:SS) converts RFC 3339 timestamps to local timezone.
    let expected_local_hms = |ts: &str| {
        chrono::DateTime::parse_from_rfc3339(ts)
            .unwrap()
            .with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string()
    };
    assert_eq!(
        format_started_at("2026-12-25T08:00:00Z"),
        expected_local_hms("2026-12-25T08:00:00Z")
    );
    assert_eq!(
        format_started_at("2026-12-25T14:32:08.123456+08:00"),
        expected_local_hms("2026-12-25T14:32:08.123456+08:00")
    );
    assert_eq!(
        format_started_at("2026-12-25t23:59:59z"),
        expected_local_hms("2026-12-25t23:59:59z")
    );
    // Non-RFC3339 inputs fall back cleanly to raw HH:MM:SS extraction.
    assert_eq!(format_started_at("2026-12-25 09:15:42"), "09:15:42");
    assert_eq!(format_started_at("07:05:09"), "07:05:09");
    // Empty, malformed, out-of-range, and multi-byte UTF-8 inputs stay safe.
    assert_eq!(format_started_at(""), "—");
    assert_eq!(format_started_at("   "), "—");
    assert_eq!(format_started_at("not-a-timestamp"), "—");
    assert_eq!(format_started_at("2026-12-25T25:00:00Z"), "—");
    assert_eq!(format_started_at("2026-12-25T12:60:00Z"), "—");
    assert_eq!(format_started_at("2026-12-25T12:34:5"), "—");
    assert_eq!(format_started_at("2026-12-25T12:34:567Z"), "—");
    assert_eq!(format_started_at("中文🚀时间测试"), "—");
    assert_eq!(format_started_at("中T12:3"), "—");

    // Protocol short labels.
    assert_eq!(format_protocol_short("HTTP/2.0", false, false), "HTTP/2");
    assert_eq!(format_protocol_short("h2", false, false), "HTTP/2");
    assert_eq!(format_protocol_short("HTTP/1.1", false, false), "HTTP/1.1");
    assert_eq!(format_protocol_short("HTTP/1.1", true, false), "WS");
    assert_eq!(format_protocol_short("HTTP/2.0", false, true), "SSE");
    assert_eq!(format_protocol_short("", false, false), "—");

    // Rules badge helper.
    assert_eq!(format_rules_badge(None, 0), None);
    assert_eq!(format_rules_badge(Some("mock"), 1), Some("mock".to_owned()));
    assert_eq!(
        format_rules_badge(Some("mock"), 3),
        Some("mock +2".to_owned())
    );
    assert_eq!(format_rules_badge(Some("  "), 2), Some("2".to_owned()));
}

#[test]
fn format_created_at_local_and_started_at_convert_rfc3339_to_local_time() {
    for raw in [
        "2026-12-26T00:08:17.283795Z",
        "2026-12-25T14:32:08.123456-05:00",
        "  2026-12-25T23:59:59Z  ",
    ] {
        let local = chrono::DateTime::parse_from_rfc3339(raw.trim())
            .unwrap()
            .with_timezone(&chrono::Local);
        assert_eq!(format_started_at(raw), local.format("%H:%M:%S").to_string());
        assert_eq!(
            format_created_at_local(raw),
            local.format("%Y-%m-%d %H:%M:%S").to_string()
        );
    }

    assert_eq!(format_created_at_local(""), "");
    assert_eq!(format_created_at_local("   "), "");
    assert_eq!(
        format_created_at_local("not-a-timestamp"),
        "not-a-timestamp"
    );
    assert_eq!(
        format_created_at_local("  2026-12-25 09:15:42  "),
        "2026-12-25 09:15:42"
    );
}

#[test]
fn flows_sort_by_started_at_orders_chronologically_with_id_tie_breaker() {
    let mut f1 = sample_flow(1, "GET", "a.dev", "/1", 200, "application/json");
    f1.created_at = "2026-12-25T08:00:05Z".to_owned();
    let mut f2 = sample_flow(2, "GET", "a.dev", "/2", 200, "application/json");
    f2.created_at = "2026-12-25T08:00:10Z".to_owned();
    let mut f3 = sample_flow(3, "GET", "a.dev", "/3", 200, "application/json");
    f3.created_at = "2026-12-25T08:00:05Z".to_owned();
    let flows = vec![f1, f2, f3];

    let sorted = |direction: FlowSortDirection| -> Vec<i64> {
        filter_and_sort_indices(
            &flows,
            FlowKindFilter::All,
            FlowMethodFilter::All,
            FlowStatusFilter::All,
            FlowSort::By {
                column: FlowSortColumn::StartedAt,
                direction,
            },
            "",
        )
        .into_iter()
        .map(|ix| flows[ix].id)
        .collect()
    };

    assert_eq!(sorted(FlowSortDirection::Desc), vec![2, 3, 1]);
    assert_eq!(sorted(FlowSortDirection::Asc), vec![3, 1, 2]);
}

#[test]
fn system_proxy_and_tap_bypass_conflict_matching_handles_exact_wildcards_and_non_matches() {
    // Exact host match (case-insensitive, ignores trailing dot).
    assert!(bypass_pattern_matches_domain(
        "data.example.net",
        "data.example.net"
    ));
    assert!(bypass_pattern_matches_domain(
        "DATA.Example.NET.",
        "data.example.net"
    ));
    assert!(!bypass_pattern_matches_domain(
        "sub.data.example.net",
        "data.example.net"
    ));

    // Leading wildcard `*.example.net` matches subdomains and same wildcard target, not suffix collisions.
    assert!(bypass_pattern_matches_domain(
        "data.example.net",
        "*.example.net"
    ));
    assert!(bypass_pattern_matches_domain(
        "a.b.example.net",
        "*.example.net"
    ));
    assert!(bypass_pattern_matches_domain(
        "*.example.net",
        "*.example.net"
    ));
    assert!(!bypass_pattern_matches_domain(
        "notexample.net",
        "*.example.net"
    ));
    assert!(!bypass_pattern_matches_domain(
        "example.net",
        "*.example.net"
    ));

    // Leading dot `.example.com` matches both apex and subdomains, not unrelated suffix.
    assert!(bypass_pattern_matches_domain(
        "api.example.com",
        ".example.com"
    ));
    assert!(bypass_pattern_matches_domain("example.com", ".example.com"));
    assert!(bypass_pattern_matches_domain(
        "*.example.com",
        ".example.com"
    ));
    assert!(!bypass_pattern_matches_domain(
        "badexample.com",
        ".example.com"
    ));

    // General wildcard suffix / prefix globs.
    assert!(bypass_pattern_matches_domain(
        "data.example.net",
        "*example.net"
    ));
    assert!(bypass_pattern_matches_domain(
        "api-v2.example.com",
        "api-*.example.com"
    ));
    assert!(!bypass_pattern_matches_domain(
        "web.example.com",
        "api-*.example.com"
    ));

    // Non-domain bypass entries (<local>, CIDR) never false-match domains.
    assert!(!bypass_pattern_matches_domain(
        "data.example.net",
        "<local>"
    ));
    assert!(!bypass_pattern_matches_domain(
        "data.example.net",
        "192.168.0.0/16"
    ));

    // Combined System Proxy bypass + Tap bypass conflict detection.
    let sysproxy_bypass = vec![
        "localhost".to_owned(),
        "*.example.net".to_owned(),
        ".internal.corp".to_owned(),
    ];
    let tap_bypass = vec!["data.example.net".to_owned(), "*.apple.com".to_owned()];

    let both = find_domain_bypass_conflicts("data.example.net", &sysproxy_bypass, &tap_bypass);
    assert_eq!(
        both,
        vec![
            BypassConflict {
                kind: BypassConflictKind::SystemProxy,
                pattern: "*.example.net".to_owned(),
            },
            BypassConflict {
                kind: BypassConflictKind::TapBypass,
                pattern: "data.example.net".to_owned(),
            },
        ]
    );

    let tap_only = find_domain_bypass_conflicts("swscan.apple.com", &sysproxy_bypass, &tap_bypass);
    assert_eq!(
        tap_only,
        vec![BypassConflict {
            kind: BypassConflictKind::TapBypass,
            pattern: "*.apple.com".to_owned(),
        }]
    );

    let none = find_domain_bypass_conflicts("api.openai.com", &sysproxy_bypass, &tap_bypass);
    assert!(none.is_empty());
}

#[test]
fn mitm_ui_prefs_round_trip_persists_columns_and_split_ratio_in_temp_dir() {
    let unique = format!(
        "verge-mitm-ui-prefs-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let temp_dir = std::env::temp_dir().join(unique);
    let _ = std::fs::remove_dir_all(&temp_dir);

    // Missing file returns None without creating anything.
    assert_eq!(load_ui_prefs(&temp_dir), None);

    // Direct save/load round-trip clamps out-of-range split_ratio and preserves columns.
    let mut columns = FlowColumnVisibility::default();
    columns.toggle(FlowColumn::Protocol);
    columns.toggle(FlowColumn::StartedAt);
    columns.toggle(FlowColumn::Size);

    save_ui_prefs(
        &temp_dir,
        MitmUiPrefs {
            columns,
            split_ratio: 0.99,
        },
    )
    .expect("save prefs");

    let expected_path = prefs_file_path(&temp_dir);
    assert_eq!(
        expected_path.file_name().and_then(|n| n.to_str()),
        Some(MITM_UI_PREFS_FILENAME)
    );
    assert!(expected_path.is_file());

    let loaded = load_ui_prefs(&temp_dir).expect("load saved prefs");
    assert_eq!(loaded.columns, columns);
    assert!((loaded.split_ratio - SPLIT_RATIO_MAX).abs() < 1e-6);

    // FlowsUiState lifecycle: load from temp_dir, mutate, persist, reload into fresh state.
    let dir_str = temp_dir.to_string_lossy().to_string();
    let mut ui = FlowsUiState::default();
    ui.ensure_ui_prefs_loaded(Some("   ")); // blank dir is a safe no-op
    assert_eq!(ui.columns, FlowColumnVisibility::default());
    assert!((ui.split_ratio - SPLIT_RATIO_DEFAULT).abs() < 1e-6);

    ui.ensure_ui_prefs_loaded(Some(&dir_str));
    assert_eq!(ui.columns, columns);
    assert!((ui.split_ratio - SPLIT_RATIO_MAX).abs() < 1e-6);

    ui.toggle_column(FlowColumn::Rules);
    ui.set_split_ratio(0.55);
    ui.persist_ui_prefs();

    let mut restarted = FlowsUiState::default();
    restarted.ensure_ui_prefs_loaded(Some(&dir_str));
    assert!(restarted.columns.is_visible(FlowColumn::Rules));
    assert!(restarted.columns.is_visible(FlowColumn::Protocol));
    assert!(!restarted.columns.is_visible(FlowColumn::Size));
    assert!((restarted.split_ratio - 0.55).abs() < 1e-6);

    // Corrupt JSON falls back gracefully to None.
    std::fs::write(&expected_path, "{ not valid json").expect("write corrupt prefs");
    assert_eq!(load_ui_prefs(&temp_dir), None);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn inspector_exposes_timing_and_optional_stream_tabs() {
    assert_eq!(InspectorTab::default(), InspectorTab::Overview);
    assert_eq!(
        InspectorTab::BASE_TABS,
        [
            InspectorTab::Overview,
            InspectorTab::Timing,
            InspectorTab::RequestHeaders,
            InspectorTab::RequestBody,
            InspectorTab::ResponseHeaders,
            InspectorTab::ResponseBody,
        ]
    );
    assert_eq!(
        InspectorTab::visible_tabs(false, false),
        InspectorTab::BASE_TABS.to_vec()
    );
    assert_eq!(
        InspectorTab::visible_tabs(true, false),
        vec![
            InspectorTab::Overview,
            InspectorTab::Timing,
            InspectorTab::RequestHeaders,
            InspectorTab::RequestBody,
            InspectorTab::ResponseHeaders,
            InspectorTab::ResponseBody,
            InspectorTab::Sse,
        ]
    );
    assert_eq!(
        InspectorTab::visible_tabs(false, true),
        vec![
            InspectorTab::Overview,
            InspectorTab::Timing,
            InspectorTab::RequestHeaders,
            InspectorTab::RequestBody,
            InspectorTab::ResponseHeaders,
            InspectorTab::ResponseBody,
            InspectorTab::Ws,
        ]
    );
    assert_eq!(
        InspectorTab::visible_tabs(true, true),
        vec![
            InspectorTab::Overview,
            InspectorTab::Timing,
            InspectorTab::RequestHeaders,
            InspectorTab::RequestBody,
            InspectorTab::ResponseHeaders,
            InspectorTab::ResponseBody,
            InspectorTab::Sse,
            InspectorTab::Ws,
        ]
    );
}

#[gpui_kit::test]
fn mitm_topbar_tabs_precede_status_pill_and_rules_tab_edits_offline(
    cx: &mut gpui_kit::TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    use gpui_kit::{AppContext as _, Modifiers, component::Root, px, size};

    use crate::{
        domain::{TapCommand, TapCommandOutput, TapRuleset},
        tap::{TapBreakpointRule, TapRuleGroup},
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
        view::MainView,
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Mitm;
            v.state.tap_status.running = false;
            v.state
                .daemon_capabilities
                .push(crate::ipc::protocol::TAP_OFFLINE_RULES_V1.into());
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 1. Segmented tabs appear before the status pill in the MitM header.
    let tabs_bounds = cx
        .debug_bounds("mitm-tab-group")
        .expect("mitm-tab-group must render");
    let status_bounds = cx
        .debug_bounds("mitm-status-badge")
        .expect("mitm-status-badge must render");
    assert!(
        tabs_bounds.right() <= status_bounds.left(),
        "segmented tabs must appear to the left of status pill: tabs={tabs_bounds:?}, status={status_bounds:?}"
    );

    // 2. Switching to Rewrite (`MitmTab::Rules`) while stopped renders the full rules editor and dispatches GetRules.
    let rules_tab = cx
        .debug_bounds("mitm-tab-rules")
        .expect("mitm-tab-rules must render");
    cx.simulate_click(rules_tab.center(), Modifiers::default());
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("mitm-rules-view").is_some(),
        "mitm-rules-view must render when capture is stopped"
    );
    assert!(
        cx.debug_bounds("mitm-rules-offline-hint").is_some(),
        "offline hint should be visible when capture is stopped"
    );

    let mut get_rules_req = None;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::GetRules)) {
            get_rules_req = Some(env);
        }
    }
    let get_rules_req = get_rules_req.expect("switching to Rules tab must dispatch GetRules");

    // 3. Deliver loaded rules response, edit group text, and save offline via Daemon IPC.
    let loaded = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "grp-1".into(),
            name: "Local Mock".into(),
            enabled: true,
            source: "api.example.com resHeaders://x-test=1".into(),
        }],
        values: BTreeMap::from([("hidden_val".into(), "keep-me".into())]),
        breakpoints: vec![TapBreakpointRule {
            id: "bp-1".into(),
            pattern: "*/checkout".into(),
            stage: "request".into(),
            enabled: true,
        }],
    };
    let resp = UiResponseEnvelope::for_request(
        &get_rules_req,
        UiResponse::Tap {
            request: TapCommand::GetRules,
            result: Ok(TapCommandOutput::Rules(loaded.clone())),
        },
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_rules_response(&resp, window, cx);
            v.state.apply_response_envelope(resp);
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_page.update(cx, |page, cx| {
                assert!(page.rules_loaded);
                assert!(!page.rules_busy);
                assert!(!page.is_rules_dirty(cx));
                page.rule_editor.update(cx, |ed, cx| {
                    ed.set_value("api.example.com resHeaders://x-test=2", window, cx);
                });
                assert!(page.is_rules_dirty(cx));
            });
        });
    });
    cx.run_until_parked();

    let save_btn = cx
        .debug_bounds("mitm-rules-save")
        .expect("mitm-rules-save must render");
    cx.simulate_click(save_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut update_req = None;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::UpdateRules { .. })) {
            update_req = Some(env);
        }
    }
    let update_req =
        update_req.expect("clicking Save offline must dispatch TapCommand::UpdateRules");
    let UiRequest::Tap(TapCommand::UpdateRules { ruleset: sent }) = &update_req.request else {
        unreachable!();
    };
    assert_eq!(
        sent.groups[0].source,
        "api.example.com resHeaders://x-test=2"
    );
    assert_eq!(
        sent.values.get("hidden_val").map(String::as_str),
        Some("keep-me"),
        "hidden ruleset.values must be preserved intact across GUI edits"
    );

    let save_resp = UiResponseEnvelope::for_request(
        &update_req,
        UiResponse::Tap {
            request: TapCommand::UpdateRules {
                ruleset: sent.clone(),
            },
            result: Ok(TapCommandOutput::Rules(sent.clone())),
        },
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_rules_response(&save_resp, window, cx);
            v.state.apply_response_envelope(save_resp);
            cx.notify();
        });
    });
    cx.run_until_parked();

    // 4. When capture is running, offline hint hides while rules view stays visible and preserves unsaved drafts.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_page.update(cx, |page, cx| {
                assert!(!page.is_rules_dirty(cx));
                page.rule_editor.update(cx, |ed, cx| {
                    ed.set_value("api.example.com resDelay://200", window, cx);
                });
                assert!(page.is_rules_dirty(cx));
            });
            v.state.tap_status.running = true;
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("mitm-rules-view").is_some());
    assert!(
        cx.debug_bounds("mitm-rules-offline-hint").is_none(),
        "offline hint should hide when capture is running"
    );
    cx.update(|_, cx| {
        let draft = view
            .read(cx)
            .mitm_page
            .read(cx)
            .rule_editor
            .read(cx)
            .value()
            .to_string();
        assert_eq!(draft, "api.example.com resDelay://200");
    });
}

#[gpui_kit::test]
fn mitm_rules_save_disabled_on_failed_initial_load_and_legacy_daemon_guards_ipc(
    cx: &mut gpui_kit::TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    use gpui_kit::{AppContext as _, Modifiers, component::Root, px, size};

    use crate::{
        domain::{AppError, ErrorCode, TapCommand, TapCommandOutput, TapRuleset},
        tap::TapRuleGroup,
        ui::{Page, UiRequest, UiResponse, UiResponseEnvelope},
        view::MainView,
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));

    // 1. Legacy daemon (no TAP_OFFLINE_RULES_V1) while stopped must NEVER emit GetRules/UpdateRules.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Mitm;
            v.state.tap_status.running = false;
            v.state.daemon_capabilities.clear();
            cx.notify();
        });
    });
    cx.run_until_parked();

    let rules_tab = cx
        .debug_bounds("mitm-tab-rules")
        .expect("mitm-tab-rules must render");
    cx.simulate_click(rules_tab.center(), Modifiers::default());
    cx.run_until_parked();

    while let Ok(env) = rx.try_recv() {
        assert!(
            !matches!(
                env.request,
                UiRequest::Tap(TapCommand::GetRules | TapCommand::UpdateRules { .. })
            ),
            "legacy daemon without TAP_OFFLINE_RULES_V1 must never receive offline rule IPC commands"
        );
    }
    cx.update(|_, cx| {
        let page = view.read(cx).mitm_page.read(cx);
        assert!(!page.rules_loaded);
        assert!(
            page.rules_error.is_some(),
            "legacy daemon stopped state should surface a clear non-crashing error notice"
        );
    });

    // 2. Modern daemon with TAP_OFFLINE_RULES_V1: failed initial GetRules leaves Save disabled.
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state
                .daemon_capabilities
                .push(crate::ipc::protocol::TAP_OFFLINE_RULES_V1.into());
            cx.notify();
        });
    });
    cx.run_until_parked();

    let reload_btn = cx
        .debug_bounds("mitm-rules-reload")
        .expect("mitm-rules-reload must render");
    cx.simulate_click(reload_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut failed_req = None;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::GetRules)) {
            failed_req = Some(env);
        }
    }
    let failed_req = failed_req.expect("clicking reload must dispatch GetRules");

    let err_resp = UiResponseEnvelope::for_request(
        &failed_req,
        UiResponse::Tap {
            request: TapCommand::GetRules,
            result: Err(AppError::new(
                ErrorCode::StorageFailed,
                "failed to parse rules.json",
            )),
        },
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_rules_response(&err_resp, window, cx);
            v.state.apply_response_envelope(err_resp);
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|_, cx| {
        let page = view.read(cx).mitm_page.read(cx);
        assert!(
            !page.rules_loaded,
            "failed initial load must keep rules_loaded false"
        );
        assert!(page.rules_error.is_some());
    });

    // Clicking disabled Save button AND invoking save_mitm_rules directly must never dispatch UpdateRules.
    let save_btn = cx
        .debug_bounds("mitm-rules-save")
        .expect("mitm-rules-save must render");
    cx.simulate_click(save_btn.center(), Modifiers::default());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.save_mitm_rules(cx);
        });
    });
    cx.run_until_parked();

    while let Ok(env) = rx.try_recv() {
        assert!(
            !matches!(env.request, UiRequest::Tap(TapCommand::UpdateRules { .. })),
            "Save must be blocked when !rules_loaded so failed load can never wipe rules.json"
        );
    }

    // 3. Once a subsequent reload succeeds, rules_loaded becomes true and Save dispatches UpdateRules.
    let reload_btn = cx
        .debug_bounds("mitm-rules-reload")
        .expect("mitm-rules-reload must render");
    cx.simulate_click(reload_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut ok_req = None;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::GetRules)) {
            ok_req = Some(env);
        }
    }
    let ok_req = ok_req.expect("second reload must dispatch GetRules");

    let loaded = TapRuleset {
        groups: vec![TapRuleGroup {
            id: "g1".into(),
            name: "Recovered".into(),
            enabled: true,
            source: "api.example.com resDelay://300".into(),
        }],
        ..TapRuleset::default()
    };
    let ok_resp = UiResponseEnvelope::for_request(
        &ok_req,
        UiResponse::Tap {
            request: TapCommand::GetRules,
            result: Ok(TapCommandOutput::Rules(loaded)),
        },
    );
    cx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.mitm_rules_response(&ok_resp, window, cx);
            v.state.apply_response_envelope(ok_resp);
            cx.notify();
        });
    });
    cx.run_until_parked();

    cx.update(|_, cx| {
        assert!(view.read(cx).mitm_page.read(cx).rules_loaded);
    });

    let save_btn = cx
        .debug_bounds("mitm-rules-save")
        .expect("mitm-rules-save must render");
    cx.simulate_click(save_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut update_sent = false;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::UpdateRules { .. })) {
            update_sent = true;
        }
    }
    assert!(
        update_sent,
        "Save button must become enabled and dispatch UpdateRules once rules load succeeds"
    );
}

#[test]
fn diagnosis_helpers_format_duration_instance_id_and_scope_summary() {
    use super::{format_diagnosis_scope_summary, format_lease_duration, short_instance_id};
    use crate::i18n::Lang;

    assert_eq!(format_lease_duration(0), "0s");
    assert_eq!(format_lease_duration(45), "45s");
    assert_eq!(format_lease_duration(60), "1m");
    assert_eq!(format_lease_duration(125), "2m 05s");
    assert_eq!(format_lease_duration(3600), "1h");
    assert_eq!(format_lease_duration(3660), "1h 1m");

    assert_eq!(short_instance_id("0123456789abcdef"), "01234567");
    assert_eq!(short_instance_id("abcd"), "abcd");

    let intersection = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        domains: vec!["api.example.com".into()],
        processes: vec!["curl".into()],
        ..TapCaptureConfig::default()
    };
    assert_eq!(
        format_diagnosis_scope_summary(Lang::En, &intersection, true),
        "api.example.com ∩ curl"
    );

    let union = intersection;
    assert_eq!(
        format_diagnosis_scope_summary(Lang::En, &union, false),
        "api.example.com · curl"
    );

    let many_domains = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        domains: vec![
            "a.dev".into(),
            "b.dev".into(),
            "c.dev".into(),
            "d.dev".into(),
        ],
        ..TapCaptureConfig::default()
    };
    assert_eq!(
        format_diagnosis_scope_summary(Lang::En, &many_domains, false),
        "a.dev, b.dev, c.dev +1"
    );

    let all_http = TapCaptureConfig {
        scope_mode: TapScopeMode::AllHttp,
        ..TapCaptureConfig::default()
    };
    assert_eq!(
        format_diagnosis_scope_summary(Lang::En, &all_http, false),
        "All HTTP"
    );
}

#[gpui_kit::test]
fn mitm_diagnosis_banner_supports_take_over_and_stop_and_hides_take_over_after_takeover(
    cx: &mut gpui_kit::TestAppContext,
) {
    use std::{cell::RefCell, rc::Rc, sync::mpsc};

    use gpui_kit::{AppContext as _, Modifiers, component::Root, px, size};

    use crate::{
        tap::{TapCommand, TapDiagnosisStatus, TapSessionStatus},
        ui::{Page, UiRequest},
        view::MainView,
    };

    cx.update(gpui_kit::init);
    let (tx, rx) = mpsc::sync_channel(32);
    let holder = Rc::new(RefCell::new(None));
    let copy = holder.clone();
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        *copy.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = holder.borrow().clone().unwrap();
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.page = Page::Mitm;
            v.state.tap_status = TapSessionStatus {
                running: true,
                instance_id: Some("a1b2c3d4deadbeef".into()),
                diagnosis: Some(TapDiagnosisStatus {
                    owner: "Claude Code".into(),
                    remaining_secs: 300,
                    max_remaining_secs: 3600,
                    taken_over: false,
                }),
                config: TapCaptureConfig {
                    scope_mode: TapScopeMode::Targeted,
                    domains: vec!["api.example.com".into()],
                    processes: vec!["curl".into()],
                    ..TapCaptureConfig::default()
                },
                ..TapSessionStatus::default()
            };
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("mitm-diagnosis-banner").is_some());
    assert!(cx.debug_bounds("mitm-diagnosis-badge").is_some());
    let take_over_btn = cx
        .debug_bounds("mitm-diagnosis-take-over")
        .expect("take-over button must render during active diagnosis");
    assert!(cx.debug_bounds("mitm-diagnosis-stop").is_some());

    cx.simulate_click(take_over_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut sent_take_over = false;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::TakeOver { instance_id }) if instance_id == "a1b2c3d4deadbeef")
        {
            sent_take_over = true;
        }
    }
    assert!(
        sent_take_over,
        "clicking Take Over must dispatch TapCommand::TakeOver"
    );

    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.tap_busy = false;
            v.state.tap_status.diagnosis = Some(TapDiagnosisStatus {
                owner: "Claude Code".into(),
                remaining_secs: 0,
                max_remaining_secs: 0,
                taken_over: true,
            });
            cx.notify();
        });
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("mitm-diagnosis-banner").is_some());
    assert!(
        cx.debug_bounds("mitm-diagnosis-take-over").is_none(),
        "take-over button must disappear once session is taken over"
    );
    let stop_btn = cx
        .debug_bounds("mitm-diagnosis-stop")
        .expect("stop button must remain available after take-over");
    cx.simulate_click(stop_btn.center(), Modifiers::default());
    cx.run_until_parked();

    let mut sent_stop = false;
    while let Ok(env) = rx.try_recv() {
        if matches!(env.request, UiRequest::Tap(TapCommand::StopInstance { instance_id }) if instance_id == "a1b2c3d4deadbeef")
        {
            sent_stop = true;
        }
    }
    assert!(sent_stop, "clicking Stop must dispatch TapCommand::Stop");
}

#[gpui_kit::test]
fn timing_tab_can_be_opened_for_a_live_flow(cx: &mut gpui_kit::TestAppContext) {
    use crate::{tap::TapTiming, ui::Page, view::MainView};
    use gpui_kit::{AppContext as _, Modifiers, component::Root, px, size};
    cx.update(gpui_kit::init);
    let (tx, _rx) = std::sync::mpsc::sync_channel(32);
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| MainView::new(tx, window, cx));
        view.update(cx, |v, cx| {
            v.state.page = Page::Mitm;
            v.state.tap_status.running = true;
            v.mitm_page.update(cx, |page, cx| {
                let mut flow = sample_flow(
                    42,
                    "GET",
                    "demo.example",
                    "/events",
                    200,
                    "text/event-stream",
                );
                flow.is_sse = true;
                flow.diagnostics.capture_active = Some(true);
                flow.diagnostics.timing = Some(Box::new(TapTiming {
                    connection_reused: Some(true),
                    first_body_byte_ms: Some(0),
                    ..Default::default()
                }));
                page.flows.push(flow);
                page.selected_flow_id = Some(42);
                page.detail_error = Some("Request body unavailable".into());
                cx.notify();
            });
        });
        Root::new(view, window, cx)
    });
    cx.simulate_resize(size(px(1100.), px(720.)));
    cx.run_until_parked();
    let button = cx.debug_bounds("mitm-insp-timing").expect("timing tab");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("mitm-timing-list").is_some());
}
