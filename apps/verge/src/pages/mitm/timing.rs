//! Timings are observations made by tapd. Phase durations can overlap. Milestones
//! share the capture clock and are ordered by observation, including rule pre-reads.
use super::*;
use crate::tap::TapTiming;

type Rows = Vec<(&'static str, String)>;

pub(super) fn latest<'a>(
    summary: &'a TapFlowSummary,
    detail: Option<&'a TapFlowDetail>,
) -> &'a TapFlowSummary {
    detail
        .map(|d| &d.summary)
        .filter(|d| d.id == summary.id && d.commit_seq >= summary.commit_seq)
        .unwrap_or(summary)
}

fn end_label(reason: &str) -> &'static str {
    match reason {
        "completed" => "mitm.timing.completed",
        "upstream_error" => "mitm.timing.upstream_error",
        "upstream_read_error" => "mitm.timing.upstream_read_error",
        "downstream_write_error" => "mitm.timing.downstream_write_error",
        "timeout" => "mitm.timing.timeout",
        "canceled" => "mitm.timing.canceled",
        "aborted" => "mitm.timing.aborted",
        "local_error" => "mitm.timing.local_error",
        _ => "common.unknown",
    }
}

// An interrupted live capture may be closed by recovery without a final sample.
pub(super) fn total_ms(flow: &TapFlowSummary) -> Option<i64> {
    if flow.diagnostics.capture_active == Some(true) {
        return None;
    }
    let completed = match &flow.diagnostics.timing {
        Some(t) => t
            .end_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty()),
        None => flow.diagnostics.capture_active == Some(false),
    };
    (completed || flow.duration_ms > 0).then_some(flow.duration_ms)
}

fn context_rows(flow: &TapFlowSummary, t: &TapTiming, lang: Lang) -> Rows {
    let diag = &flow.diagnostics;
    let mut rows = Rows::new();
    let route = if t.local_mock == Some(true) {
        Some("mitm.timing.mock")
    } else {
        match t.transport_mode.as_deref() {
            Some("direct") => Some("mitm.timing.direct"),
            Some("upstream_proxy") => Some("mitm.timing.proxy"),
            Some("local_mock") => Some("mitm.timing.mock"),
            _ => None,
        }
    };
    if let Some(key) = route {
        let mut path = tr(lang, key).to_owned();
        if key == "mitm.timing.proxy"
            && let Some(scheme) = t
                .proxy_scheme
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            path = format!("{} {path}", scheme.to_ascii_uppercase());
        }
        rows.push(("mitm.timing.route", path));
    }
    if let Some(reused) = t.connection_reused {
        rows.push((
            "mitm.timing.connection",
            tr(
                lang,
                if reused {
                    "mitm.timing.reused"
                } else {
                    "mitm.timing.new"
                },
            )
            .into(),
        ));
    }
    if let Some(status) = t.proxy_connect_status.filter(|n| *n > 0) {
        rows.push(("mitm.timing.tunnel", format!("HTTP {status}")));
    } else if t.proxy_connect_used == Some(true) {
        rows.push((
            "mitm.timing.tunnel",
            tr(lang, "mitm.timing.attempted").into(),
        ));
    }

    let edits: Vec<_> = [
        (t.local_response_edited, "mitm.timing.edited"),
        (t.response_body_preread, "mitm.timing.preread"),
        (t.response_body_replaced, "mitm.timing.replaced"),
    ]
    .into_iter()
    .filter(|(yes, _)| *yes == Some(true))
    .map(|(_, key)| tr(lang, key))
    .collect();
    if !edits.is_empty() {
        rows.push((
            "mitm.timing.processing",
            edits.join(if lang == Lang::ZhCn { "、" } else { ", " }),
        ));
    }
    if let Some(progress) = &diag.stream_progress
        && (flow.is_sse || progress.sse_comment_count > 0)
    {
        rows.push((
            "mitm.overview.comments",
            progress.sse_comment_count.to_string(),
        ));
    }
    if diag.capture_active == Some(true) {
        rows.push((
            "mitm.overview.total_duration",
            tr(lang, "mitm.overview.streaming").into(),
        ));
    } else {
        if let Some(reason) = t.end_reason.as_deref().filter(|r| !r.trim().is_empty()) {
            rows.push(("mitm.timing.end", tr(lang, end_label(reason)).into()));
        }
        if let Some(ms) = total_ms(flow) {
            rows.push(("mitm.overview.total_duration", format!("{ms} ms")));
        }
    }
    rows
}

fn phase_rows(t: &TapTiming) -> Rows {
    [
        ("mitm.timing.request_rules", t.request_rules_ms),
        ("mitm.timing.proxy_dns", t.proxy_dns_ms),
        ("mitm.timing.proxy_tcp", t.proxy_tcp_ms),
        ("mitm.timing.proxy_tls", t.proxy_tls_ms),
        ("mitm.timing.connect", t.proxy_connect_ms),
        ("mitm.timing.dns", t.dns_ms),
        ("mitm.timing.tcp", t.tcp_ms),
        ("mitm.timing.tls", t.tls_ms),
        ("mitm.timing.response_rules", t.response_rules_ms),
        ("mitm.overview.rule_delay", t.rule_delay_ms),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|ms| (key, format!("{ms} ms"))))
    .collect()
}

fn milestones(flow: &TapFlowSummary, t: &TapTiming) -> Rows {
    let p = flow.diagnostics.stream_progress.as_ref();
    let mut points: Vec<_> = [
        ("mitm.timing.ready", t.conn_ready_at_ms),
        ("mitm.timing.sent", t.request_sent_at_ms),
        ("mitm.timing.first_response", t.first_response_byte_at_ms),
        ("mitm.overview.upstream_headers", t.upstream_headers_at_ms),
        ("mitm.overview.headers_timing", flow.diagnostics.headers_ms),
        ("mitm.overview.first_byte", t.first_body_byte_ms),
        ("mitm.overview.first_write", t.first_downstream_write_at_ms),
        ("mitm.overview.first_flush", t.first_downstream_flush_at_ms),
        (
            "mitm.overview.first_comment",
            p.and_then(|p| p.first_sse_comment_ms),
        ),
        (
            "mitm.timing.last_comment",
            p.filter(|p| p.sse_comment_count > 1)
                .and_then(|p| p.last_sse_comment_ms),
        ),
        (
            "mitm.overview.first_event",
            p.and_then(|p| p.first_sse_event_ms),
        ),
        (
            "mitm.overview.last_activity",
            p.and_then(|p| p.last_activity_ms),
        ),
        (
            if flow.is_websocket {
                "mitm.timing.ws_end"
            } else {
                "mitm.timing.body_end"
            },
            t.body_end_ms,
        ),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|ms| (key, ms)))
    .collect();
    points.sort_by_key(|&(_, ms)| ms);
    points
        .into_iter()
        .map(|(key, ms)| (key, format!("+{ms} ms")))
        .collect()
}

pub(super) fn render(flow: &TapFlowSummary, lang: Lang, cx: &App) -> AnyElement {
    let empty = TapTiming::default();
    let timing = flow.diagnostics.timing.as_deref().unwrap_or(&empty);
    let phases = phase_rows(timing);
    let points = milestones(flow, timing);
    let no_samples = phases.is_empty() && points.is_empty();
    let sections = [
        ("mitm.timing.summary", context_rows(flow, timing, lang)),
        ("mitm.timing.phases", phases),
        ("mitm.timing.points", points),
    ];
    let hairline = ink(c::HAIRLINE, cx);
    let mono = SharedString::new_static(typeface::MONO);
    v_flex()
        .debug_selector(|| "mitm-timing-list".into())
        .w_full()
        .p_n(space::_14)
        .gap_n(space::_12)
        .children(
            sections
                .into_iter()
                .filter(|(_, rows)| !rows.is_empty())
                .map(|(title, rows)| {
                    v_flex()
                        .w_full()
                        .gap_n(space::_4)
                        .child(
                            div()
                                .type_style(style::LABEL_MEDIUM)
                                .fg(cx)
                                .pb_n(space::_2)
                                .child(tr(lang, title)),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .hairline_card(radius::CARD, c::CARD, cx)
                                .children(rows.into_iter().enumerate().map(|(ix, (label, value))| {
                                    h_flex()
                                        .w_full()
                                        .px_n(space::_12)
                                        .py_n(space::_8)
                                        .gap_n(space::_12)
                                        .items_start()
                                        .when(ix > 0, |row| row.border_t_1().border_color(hairline))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .type_style(style::LABEL)
                                                .muted_fg(cx)
                                                .child(tr(lang, label)),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .max_w(relative(0.55))
                                                .text_right()
                                                .font_family(mono.clone())
                                                .type_style(style::LABEL.tabular())
                                                .fg(cx)
                                                .child(value),
                                        )
                                })),
                        )
                }),
        )
        .child(div().type_style(style::CAPTION).muted_fg(cx).child(tr(
            lang,
            if no_samples {
                "mitm.timing.no_samples"
            } else {
                "mitm.timing.note"
            },
        )))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Lang, TapFlowDetail, TapFlowSummary, TapTiming, context_rows, latest, milestones,
        phase_rows,
    };
    use crate::tap::TapStreamProgress;

    #[test]
    fn timings_separate_proxy_phases_from_offsets_and_preserve_zero() {
        let t = TapTiming {
            transport_mode: Some("upstream_proxy".into()),
            proxy_scheme: Some("https".into()),
            proxy_connect_used: Some(true),
            proxy_connect_status: Some(200),
            proxy_dns_ms: Some(0),
            proxy_tcp_ms: Some(17),
            proxy_tls_ms: Some(22),
            proxy_connect_ms: Some(11),
            tls_ms: Some(14),
            response_body_preread: Some(true),
            upstream_headers_at_ms: Some(124),
            first_body_byte_ms: Some(135),
            first_downstream_write_at_ms: Some(8042),
            first_downstream_flush_at_ms: Some(8042),
            ..Default::default()
        };
        let mut flow = TapFlowSummary::default();
        flow.diagnostics.headers_ms = Some(8021);
        flow.diagnostics.stream_progress = Some(TapStreamProgress {
            first_sse_comment_ms: Some(8043),
            last_sse_comment_ms: Some(8043),
            sse_comment_count: 1,
            ..Default::default()
        });
        assert_eq!(
            phase_rows(&t),
            [
                ("mitm.timing.proxy_dns", "0 ms".into()),
                ("mitm.timing.proxy_tcp", "17 ms".into()),
                ("mitm.timing.proxy_tls", "22 ms".into()),
                ("mitm.timing.connect", "11 ms".into()),
                ("mitm.timing.tls", "14 ms".into()),
            ]
        );
        assert_eq!(
            milestones(&flow, &t),
            [
                ("mitm.overview.upstream_headers", "+124 ms".into()),
                ("mitm.overview.first_byte", "+135 ms".into()),
                ("mitm.overview.headers_timing", "+8021 ms".into()),
                ("mitm.overview.first_write", "+8042 ms".into()),
                ("mitm.overview.first_flush", "+8042 ms".into()),
                ("mitm.overview.first_comment", "+8043 ms".into()),
            ]
        );
        let rows = context_rows(&flow, &t, Lang::En);
        assert!(rows.contains(&("mitm.timing.route", "HTTPS Proxy".into())));
        assert!(rows.contains(&("mitm.timing.tunnel", "HTTP 200".into())));
    }

    #[test]
    fn empty_legacy_flows_and_local_mocks_do_not_invent_connection_times() {
        let mut flow = TapFlowSummary::default();
        let mut t = TapTiming::default();
        assert!(context_rows(&flow, &t, Lang::ZhCn).is_empty());
        assert!(phase_rows(&t).is_empty() && milestones(&flow, &t).is_empty());
        t.local_mock = Some(true);
        t.rule_delay_ms = Some(30);
        flow.diagnostics.capture_active = Some(true);
        assert_eq!(context_rows(&flow, &t, Lang::ZhCn)[0].1, "本地模拟响应");
        assert_eq!(
            phase_rows(&t),
            [("mitm.overview.rule_delay", "30 ms".into())]
        );
        flow.diagnostics.capture_active = Some(false);
        t.end_reason = Some("downstream_write_error".into());
        assert!(
            context_rows(&flow, &t, Lang::ZhCn)
                .contains(&("mitm.timing.end", "下游写入失败".into()))
        );
    }

    #[test]
    fn interrupted_streams_do_not_invent_zero_duration() {
        let mut flow = TapFlowSummary {
            is_websocket: true,
            ..Default::default()
        };
        flow.diagnostics.capture_active = Some(false);
        let mut timing = TapTiming {
            proxy_connect_status: Some(0),
            proxy_scheme: Some(" ".into()),
            transport_mode: Some("upstream_proxy".into()),
            body_end_ms: Some(41),
            ..Default::default()
        };
        flow.diagnostics.timing = Some(Box::new(timing.clone()));
        assert_eq!(
            context_rows(&flow, &timing, Lang::En),
            [("mitm.timing.route", "Proxy".into())]
        );
        assert_eq!(
            milestones(&flow, &timing),
            [("mitm.timing.ws_end", "+41 ms".into())]
        );
        timing.end_reason = Some("completed".into());
        timing.body_end_ms = Some(0);
        flow.diagnostics.timing = Some(Box::new(timing.clone()));
        assert!(
            context_rows(&flow, &timing, Lang::En)
                .contains(&("mitm.overview.total_duration", "0 ms".into()))
        );
    }

    #[test]
    fn timing_uses_newest_summary_for_same_flow() {
        let flow = TapFlowSummary {
            id: 42,
            commit_seq: 3,
            ..Default::default()
        };
        let mut detail = TapFlowDetail::default();
        detail.summary.id = 42;
        detail.summary.commit_seq = 2;
        assert_eq!(latest(&flow, Some(&detail)).commit_seq, 3);
        detail.summary.commit_seq = 4;
        assert_eq!(latest(&flow, Some(&detail)).commit_seq, 4);
        detail.summary.id = 43;
        assert_eq!(latest(&flow, Some(&detail)).id, 42);
    }
}
