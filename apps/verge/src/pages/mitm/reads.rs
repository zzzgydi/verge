use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance,
    domain::{McpAuditEntry, TapSessionStatus},
    i18n::{self, Lang, tr},
    pages::settings::mcp::{self, ParsedAuditReadScope},
    view::MainView,
};

const MAX_VISIBLE_FLOW_READS: usize = 5;

#[derive(Clone, Debug, Eq, PartialEq)]
struct FlowReadRecord {
    id: u64,
    caller: String,
    scope_text: String,
    time_text: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct FlowReadSummary {
    records: Vec<FlowReadRecord>,
    total_count: usize,
}

fn collect_flow_reads(
    tap_status: &TapSessionStatus,
    recent_calls: &[McpAuditEntry],
    flow_id: i64,
    lang: Lang,
    limit: usize,
) -> FlowReadSummary {
    if flow_id <= 0 || !tap_status.running || limit == 0 {
        return FlowReadSummary::default();
    }

    let mut matched: Vec<(&McpAuditEntry, ParsedAuditReadScope)> = recent_calls
        .iter()
        .filter_map(|entry| {
            let locator = mcp::parse_tap_flow_audit(entry)?;
            if locator.flow_id != flow_id
                || !mcp::matches_current_tap_instance(tap_status, &locator.instance_id)
            {
                return None;
            }
            Some((entry, locator.read_scope))
        })
        .collect();

    matched.sort_by(|(a, _), (b, _)| b.timestamp.cmp(&a.timestamp).then_with(|| b.id.cmp(&a.id)));

    let total_count = matched.len();
    let records = matched
        .into_iter()
        .take(limit)
        .map(|(entry, scope)| FlowReadRecord {
            id: entry.id,
            caller: mcp::display_client_name(lang, entry),
            scope_text: scope.display(lang),
            time_text: mcp::format_audit_time(entry.timestamp),
        })
        .collect();

    FlowReadSummary {
        records,
        total_count,
    }
}

pub(super) fn render_flow_reads(
    view: &MainView,
    flow_id: i64,
    cx: &mut Context<MainView>,
) -> Option<AnyElement> {
    let recent_calls = view
        .state
        .mcp_snapshot
        .as_ref()
        .map(|snapshot| snapshot.recent_calls.as_slice())?;
    let lang = view.lang();
    let summary = collect_flow_reads(
        &view.state.tap_status,
        recent_calls,
        flow_id,
        lang,
        MAX_VISIBLE_FLOW_READS,
    );
    if summary.records.is_empty() {
        return None;
    }

    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let dark = cx.theme().is_dark();
    let muted_fg = cx.theme().muted_foreground;
    let visible_count = summary.records.len();
    let total_count = summary.total_count;

    let rows = v_flex()
        .w_full()
        .rounded(px(6.))
        .bg(cx.theme().muted.opacity(if dark { 0.5 } else { 0.65 }))
        .border_1()
        .border_color(hairline.opacity(0.7))
        .overflow_hidden()
        .children(summary.records.into_iter().enumerate().map(|(ix, record)| {
            let entry_id = record.id;
            let scope_label = i18n::fmt(
                lang,
                "mcp.audit.scope_label",
                &[("scope", &record.scope_text)],
            );
            v_flex()
                .debug_selector(move || format!("mitm-flow-read-{entry_id}"))
                .w_full()
                .px(px(10.))
                .py(px(6.))
                .gap(px(2.))
                .when(ix + 1 < visible_count, |row| {
                    row.border_b_1().border_color(hairline.opacity(0.5))
                })
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_medium()
                                .truncate()
                                .text_color(cx.theme().foreground)
                                .child(record.caller),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .font_family(mono.clone())
                                .font_features(appearance::tabular_nums())
                                .text_size(px(11.))
                                .text_color(muted_fg)
                                .child(record.time_text),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("mitm-flow-read-scope-{entry_id}"))
                        .w_full()
                        .min_w_0()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(cx.theme().primary)
                        .child(scope_label),
                )
        }));

    Some(
        v_flex()
            .debug_selector(|| "mitm-flow-reads".into())
            .w_full()
            .gap_1p5()
            .pt_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, "mitm.overview.reads.title")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(cx.theme().muted)
                                    .font_family(mono.clone())
                                    .font_features(appearance::tabular_nums())
                                    .text_size(px(10.5))
                                    .text_color(muted_fg)
                                    .child(total_count.to_string()),
                            ),
                    )
                    .child(
                        Button::new("mitm-flow-reads-full-audit")
                            .debug_selector(|| "mitm-flow-reads-full-audit".into())
                            .ghost()
                            .xsmall()
                            .cursor_pointer()
                            .label(tr(lang, "mitm.overview.reads.full_audit"))
                            .tooltip(tr(lang, "mitm.overview.reads.full_audit_tooltip"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_mcp_audit_dialog(window, cx);
                            })),
                    ),
            )
            .child(rows)
            .when(total_count > visible_count, |col| {
                col.child(
                    div()
                        .debug_selector(|| "mitm-flow-reads-truncated".into())
                        .text_size(px(11.))
                        .text_color(muted_fg)
                        .child(i18n::fmt(
                            lang,
                            "mitm.overview.reads.truncated",
                            &[
                                ("shown", &visible_count.to_string()),
                                ("total", &total_count.to_string()),
                            ],
                        )),
                )
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Lang, MAX_VISIBLE_FLOW_READS, MainView, McpAuditEntry, TapSessionStatus,
        collect_flow_reads, render_flow_reads,
    };
    use crate::domain::{McpAuthKind, McpCallKind, McpSnapshot};

    fn running_status(instance_id: &str) -> TapSessionStatus {
        TapSessionStatus {
            running: true,
            instance_id: Some(instance_id.to_owned()),
            ..TapSessionStatus::default()
        }
    }

    fn audit_entry(
        id: u64,
        timestamp: i64,
        client_name: &str,
        target: &str,
        ok: bool,
        summary: &str,
    ) -> McpAuditEntry {
        McpAuditEntry {
            id,
            timestamp,
            client_name: client_name.to_owned(),
            auth_kind: McpAuthKind::OAuth,
            kind: McpCallKind::Tool,
            target: target.to_owned(),
            write_action: false,
            ok,
            summary: summary.to_owned(),
        }
    }

    #[test]
    fn collect_flow_reads_enforces_strict_same_instance_and_flow_id() {
        let status = running_status("a1b2c3d4");
        let mut resource_entry = audit_entry(
            5,
            1_700_000_005,
            "Claude Code",
            "tap_get_flow",
            true,
            "MitM[a1b2c3d4] flow #42 metadata",
        );
        resource_entry.kind = McpCallKind::Resource;

        let calls = vec![
            audit_entry(
                1,
                1_700_000_001,
                "Claude Code",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #42 metadata",
            ),
            audit_entry(
                2,
                1_700_000_002,
                "Cursor",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #42 (metadata, response body), 1024 bytes",
            ),
            // Different instance, same flow_id.
            audit_entry(
                3,
                1_700_000_003,
                "Codex",
                "tap_inspect_flow",
                true,
                "MitM[deadbeef] flow #42 (metadata, response body), 512 bytes",
            ),
            // Same instance, different flow_id.
            audit_entry(
                4,
                1_700_000_004,
                "Cursor",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #99 metadata",
            ),
            // Non-tool call.
            resource_entry,
            // Failed call.
            audit_entry(
                6,
                1_700_000_006,
                "Claude Code",
                "tap_inspect_flow",
                false,
                "MitM[a1b2c3d4] flow #42 (metadata), 64 bytes",
            ),
            // Non-flow tool.
            audit_entry(
                7,
                1_700_000_007,
                "Claude Code",
                "tap_list_flows",
                true,
                "MitM[a1b2c3d4] flow #42 metadata",
            ),
            // Malformed prefix.
            audit_entry(
                8,
                1_700_000_008,
                "Claude Code",
                "tap_get_flow",
                true,
                "Loaded MitM[a1b2c3d4] flow #42 metadata",
            ),
        ];

        let summary = collect_flow_reads(&status, &calls, 42, Lang::En, MAX_VISIBLE_FLOW_READS);
        assert_eq!(summary.total_count, 2);
        let ids: Vec<u64> = summary.records.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![2, 1]);
        assert_eq!(summary.records[0].caller, "Cursor");
        assert_eq!(summary.records[0].scope_text, "metadata, response body");
        assert_eq!(summary.records[1].caller, "Claude Code");
        assert_eq!(summary.records[1].scope_text, "metadata only");

        // Stopped session or invalid flow_id must never match.
        let mut stopped = status.clone();
        stopped.running = false;
        assert!(
            collect_flow_reads(&stopped, &calls, 42, Lang::En, MAX_VISIBLE_FLOW_READS)
                .records
                .is_empty()
        );
        assert!(
            collect_flow_reads(&status, &calls, 0, Lang::En, MAX_VISIBLE_FLOW_READS)
                .records
                .is_empty()
        );
        assert!(
            collect_flow_reads(&status, &calls, -1, Lang::En, MAX_VISIBLE_FLOW_READS)
                .records
                .is_empty()
        );
        let missing_instance = TapSessionStatus {
            running: true,
            instance_id: None,
            ..TapSessionStatus::default()
        };
        assert!(
            collect_flow_reads(
                &missing_instance,
                &calls,
                42,
                Lang::En,
                MAX_VISIBLE_FLOW_READS
            )
            .records
            .is_empty()
        );
    }

    #[test]
    fn collect_flow_reads_sorts_most_recent_first_and_limits_rows() {
        let status = running_status("a1b2c3d4");
        // Unsorted input including duplicate timestamps resolved by higher audit id.
        let calls = vec![
            audit_entry(
                10,
                1_700_000_100,
                "Client A",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #7 metadata",
            ),
            audit_entry(
                14,
                1_700_000_500,
                "Client E",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #7 (metadata, SSE), 300 bytes",
            ),
            audit_entry(
                12,
                1_700_000_300,
                "Client C",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #7 metadata",
            ),
            audit_entry(
                16,
                1_700_000_500,
                "Client G",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #7 (metadata, response headers), 200 bytes",
            ),
            audit_entry(
                11,
                1_700_000_200,
                "Client B",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #7 metadata",
            ),
            audit_entry(
                15,
                1_700_000_600,
                "Client F",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #7 (metadata, request body, response body), 900 bytes",
            ),
            audit_entry(
                13,
                1_700_000_400,
                "Client D",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #7 metadata",
            ),
        ];

        let summary = collect_flow_reads(&status, &calls, 7, Lang::En, MAX_VISIBLE_FLOW_READS);
        assert_eq!(summary.total_count, 7);
        assert_eq!(summary.records.len(), MAX_VISIBLE_FLOW_READS);
        let ids: Vec<u64> = summary.records.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![15, 16, 14, 13, 12]);
    }

    #[test]
    fn collect_flow_reads_never_leaks_business_params_or_raw_summary() {
        let status = running_status("a1b2c3d4");
        let calls = vec![
            audit_entry(
                1,
                1_700_000_001,
                "Claude Code",
                "tap_get_flow",
                true,
                "MitM[a1b2c3d4] flow #42 https://internal.corp/pay?card=4242&token=secret_tok",
            ),
            audit_entry(
                2,
                1_700_000_002,
                "Cursor",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #42 (metadata, Authorization=Bearer_xyz, response body), 9876 bytes",
            ),
            audit_entry(
                3,
                1_700_000_003,
                "Codex",
                "tap_inspect_flow",
                true,
                "MitM[a1b2c3d4] flow #42 secret_param=123&api_key=leak_me",
            ),
        ];

        for lang in [Lang::En, Lang::ZhCn] {
            let summary = collect_flow_reads(&status, &calls, 42, lang, MAX_VISIBLE_FLOW_READS);
            assert_eq!(summary.total_count, 3);
            for record in &summary.records {
                for forbidden in [
                    "internal.corp",
                    "4242",
                    "secret_tok",
                    "Authorization",
                    "Bearer_xyz",
                    "9876",
                    "bytes",
                    "secret_param",
                    "api_key",
                    "leak_me",
                ] {
                    assert!(
                        !record.scope_text.contains(forbidden)
                            && !record.caller.contains(forbidden)
                            && !record.time_text.contains(forbidden),
                        "must never leak {forbidden:?} in rendered record: {record:?}"
                    );
                }
            }
        }

        let en = collect_flow_reads(&status, &calls, 42, Lang::En, MAX_VISIBLE_FLOW_READS);
        assert_eq!(en.records[0].scope_text, "flow details");
        assert_eq!(en.records[1].scope_text, "metadata, response body, other");
        assert_eq!(en.records[2].scope_text, "metadata only");

        let zh = collect_flow_reads(&status, &calls, 42, Lang::ZhCn, MAX_VISIBLE_FLOW_READS);
        assert_eq!(zh.records[0].scope_text, "详情内容");
        assert_eq!(zh.records[1].scope_text, "元数据、响应体、其他");
        assert_eq!(zh.records[2].scope_text, "仅元数据");
    }

    #[test]
    fn collect_flow_reads_formats_static_token_and_unknown_callers() {
        let status = running_status("a1b2c3d4");
        let mut static_entry = audit_entry(
            1,
            1_700_000_002,
            "Static Bearer Token",
            "tap_get_flow",
            true,
            "MitM[a1b2c3d4] flow #5 metadata",
        );
        static_entry.auth_kind = McpAuthKind::StaticToken;

        let blank_oauth = audit_entry(
            2,
            1_700_000_001,
            "   ",
            "tap_inspect_flow",
            true,
            "MitM[a1b2c3d4] flow #5 (metadata, path, query, request headers, WS), 256 bytes",
        );

        let en = collect_flow_reads(
            &status,
            &[static_entry.clone(), blank_oauth.clone()],
            5,
            Lang::En,
            MAX_VISIBLE_FLOW_READS,
        );
        assert_eq!(en.records[0].caller, "Static Token");
        assert_eq!(en.records[1].caller, "Unknown");
        assert_eq!(
            en.records[1].scope_text,
            "metadata, path, query, request headers, WS"
        );

        let zh = collect_flow_reads(
            &status,
            &[static_entry, blank_oauth],
            5,
            Lang::ZhCn,
            MAX_VISIBLE_FLOW_READS,
        );
        assert_eq!(zh.records[0].caller, "静态令牌");
        assert_eq!(zh.records[1].caller, "未知");
        assert_eq!(
            zh.records[1].scope_text,
            "元数据、路径、查询参数、请求头、WS"
        );
    }

    #[gpui_kit::test]
    fn render_flow_reads_returns_none_when_unmatched_and_opens_full_audit_when_matched(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        use crate::{domain::RealtimeEvent, ui::Page};
        use gpui_kit::{AppContext as _, Modifiers, component::Root, px, size};

        cx.update(gpui_kit::init);
        let (tx, _rx) = mpsc::sync_channel(64);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let main = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(main.clone());
            main.update(cx, |v, cx| {
                v.state.page = Page::Mitm;
                v.mitm_page.update(cx, |page, cx| {
                    page.flows.push(super::super::tests::sample_flow(
                        42,
                        "GET",
                        "demo.example",
                        "/",
                        200,
                        "text/plain",
                    ));
                    page.selected_flow_id = Some(42);
                    cx.notify();
                });
            });
            Root::new(main, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        cx.simulate_resize(size(px(1200.), px(720.)));
        cx.run_until_parked();

        // No snapshot / stopped session -> returns None and renders nothing.
        assert!(cx.debug_bounds("mitm-flow-reads").is_none());

        // Populate 6 matching reads + 1 other-instance read + 1 other-flow read.
        let mut recent_calls = vec![
            audit_entry(
                100,
                1_700_000_900,
                "Other Instance",
                "tap_inspect_flow",
                true,
                "MitM[bbbb2222] flow #42 (metadata, response body), 128 bytes",
            ),
            audit_entry(
                101,
                1_700_000_901,
                "Other Flow",
                "tap_get_flow",
                true,
                "MitM[aaaa1111] flow #99 metadata",
            ),
        ];
        for i in 1..=6u64 {
            recent_calls.push(audit_entry(
                i,
                1_700_000_000 + i as i64,
                "Claude Code",
                "tap_inspect_flow",
                true,
                "MitM[aaaa1111] flow #42 (metadata, response body), 512 bytes",
            ));
        }

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.tap_status = running_status("aaaa1111");
                v.state.mcp_snapshot = Some(McpSnapshot::default());
                for entry in recent_calls {
                    v.state.apply_realtime(RealtimeEvent::McpActivity(entry));
                }
                assert!(render_flow_reads(v, 999, cx).is_none());
                assert!(render_flow_reads(v, 42, cx).is_some());
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("mitm-flow-reads").is_some());
        assert!(cx.debug_bounds("mitm-flow-reads-truncated").is_some());
        // Top 5 most recent (ids 6, 5, 4, 3, 2) are rendered; oldest (id 1) and non-matches are not.
        for selector in [
            "mitm-flow-read-6",
            "mitm-flow-read-5",
            "mitm-flow-read-4",
            "mitm-flow-read-3",
            "mitm-flow-read-2",
            "mitm-flow-read-scope-6",
        ] {
            assert!(
                cx.debug_bounds(selector).is_some(),
                "expected visible {selector}"
            );
        }
        assert!(cx.debug_bounds("mitm-flow-read-1").is_none());
        assert!(cx.debug_bounds("mitm-flow-read-100").is_none());
        assert!(cx.debug_bounds("mitm-flow-read-101").is_none());

        // Clicking the full audit entry opens the existing Settings MCP audit dialog.
        let full_audit_btn = cx
            .debug_bounds("mitm-flow-reads-full-audit")
            .expect("full audit button must render");
        cx.simulate_click(full_audit_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("mcp-audit-dialog-scroll").is_some());

        // Switching instance hides all reads from the previous instance.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.tap_status.instance_id = Some("cccc3333".into());
                assert!(render_flow_reads(v, 42, cx).is_none());
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("mitm-flow-reads").is_none());
    }
}
