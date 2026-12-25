use std::collections::BTreeMap;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    notification::Notification,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{
    FlowKindFilter, InspectorTab, filter_flows, format_body_for_display, format_duration_ms,
    format_headers_for_edit, method_color, parse_header_lines, section_bar, semantic_pill,
    status_color,
};
use crate::appearance::{self, metrics};
use crate::i18n::{self, Lang, tr};
use crate::pages::{EmptyState, selectable_text};
use crate::tap::{TapBreakpointEdit, TapComposeRequest, TapFlowDetail, TapFlowSummary};
use crate::view::MainView;

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let state = view.mitm_page.read(cx);
    let show_bp = state.show_breakpoints_panel;
    let show_compose = state.show_compose_panel;
    let stream_error = state.stream_error.clone();
    let hairline = cx.theme().border;

    v_flex()
        .id("mitm-flows-view")
        .debug_selector(|| "mitm-flows-view".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(render_filter_strip(view, hairline, cx))
        .when_some(stream_error, |col, error| {
            col.child(
                div()
                    .px(px(16.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(hairline)
                    .child(Alert::warning("mitm-stream-error", error)),
            )
        })
        .when(show_bp, |col| {
            col.child(render_breakpoints_panel(view, hairline, cx))
        })
        .when(show_compose, |col| {
            col.child(render_compose_panel(view, hairline, cx))
        })
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(render_flow_list(view, hairline, cx))
                .child(render_inspector(view, hairline, cx)),
        )
        .into_any_element()
}

fn render_filter_strip(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    const KINDS: [FlowKindFilter; 6] = [
        FlowKindFilter::All,
        FlowKindFilter::Api,
        FlowKindFilter::Sse,
        FlowKindFilter::Ws,
        FlowKindFilter::Error,
        FlowKindFilter::Matched,
    ];
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let current_kind = state.flow_kind;
    let search = state.flow_search.clone();
    let pending_bp_count = state.pending_bp_count;
    let show_bp = state.show_breakpoints_panel;
    let show_compose = state.show_compose_panel;
    let has_flows = !state.flows.is_empty();

    let bp_label = if pending_bp_count > 0 {
        i18n::fmt(
            lang,
            "mitm.flows.breakpoints_count",
            &[("count", &pending_bp_count.to_string())],
        )
    } else {
        tr(lang, "mitm.flows.breakpoints").to_owned()
    };

    h_flex()
        .id("mitm-filter-bar")
        .debug_selector(|| "mitm-filter-bar".into())
        .w_full()
        .flex_shrink_0()
        .px(px(16.))
        .py(px(8.))
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .border_b_1()
        .border_color(hairline)
        .bg(cx.theme().background)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .w(px(210.))
                        .child(Input::new(&search).small().cleanable(true)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(3.))
                        .children(KINDS.map(|kind| {
                            let active = current_kind == kind;
                            let (id, label_key) = match kind {
                                FlowKindFilter::All => ("mitm-kind-all", "mitm.kind.all"),
                                FlowKindFilter::Api => ("mitm-kind-api", "mitm.kind.api"),
                                FlowKindFilter::Sse => ("mitm-kind-sse", "mitm.kind.sse"),
                                FlowKindFilter::Ws => ("mitm-kind-ws", "mitm.kind.ws"),
                                FlowKindFilter::Error => ("mitm-kind-err", "mitm.kind.error"),
                                FlowKindFilter::Matched => ("mitm-kind-rule", "mitm.kind.matched"),
                            };
                            Button::new(id)
                                .debug_selector(move || id.into())
                                .ghost()
                                .xsmall()
                                .h(px(24.))
                                .px_2()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(transparent_black())
                                .label(tr(lang, label_key))
                                .selected(active)
                                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                                .when(active, |btn| {
                                    btn.bg(cx.theme().accent)
                                        .text_color(cx.theme().accent_foreground)
                                        .border_color(cx.theme().list_active_border.opacity(0.7))
                                        .font_medium()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.flow_kind = kind;
                                        cx.notify();
                                    });
                                }))
                        })),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .child(
                    Button::new("mitm-breakpoints-btn")
                        .debug_selector(|| "mitm-breakpoints-btn".into())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .when(pending_bp_count > 0 || show_bp, |btn| {
                            btn.outline()
                                .bg(cx.theme().warning.opacity(if cx.theme().is_dark() {
                                    0.18
                                } else {
                                    0.12
                                }))
                                .border_color(cx.theme().warning.opacity(0.5))
                                .text_color(cx.theme().warning)
                        })
                        .when(pending_bp_count == 0 && !show_bp, |btn| btn.outline())
                        .label(bp_label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mitm_page.update(cx, |page, cx| {
                                page.show_breakpoints_panel = !page.show_breakpoints_panel;
                                if page.show_breakpoints_panel {
                                    page.show_compose_panel = false;
                                    page.refresh_pending_breakpoints(cx);
                                }
                                cx.notify();
                            });
                        })),
                )
                .child(
                    Button::new("mitm-compose-btn")
                        .debug_selector(|| "mitm-compose-btn".into())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .when(show_compose, |btn| btn.primary())
                        .when(!show_compose, |btn| btn.outline())
                        .icon(IconName::Play)
                        .label(tr(lang, "mitm.flows.compose"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mitm_page.update(cx, |page, cx| {
                                page.show_compose_panel = !page.show_compose_panel;
                                if page.show_compose_panel {
                                    page.show_breakpoints_panel = false;
                                }
                                cx.notify();
                            });
                        })),
                )
                .child(
                    Button::new("mitm-clear-btn")
                        .debug_selector(|| "mitm-clear-btn".into())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .disabled(!has_flows)
                        .label(tr(lang, "mitm.flows.clear"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.mitm_page.update(cx, |page, cx| page.clear_flows(cx));
                            window.push_notification(
                                Notification::info(tr(this.lang(), "mitm.flows.cleared")),
                                cx,
                            );
                        })),
                ),
        )
        .into_any_element()
}

fn render_breakpoints_panel(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let pending = state.pending_breakpoints.clone();
    let active_id = state.active_bp_id.clone();
    let busy = state.bp_busy;
    let method_input = state.bp_edit_method.clone();
    let url_input = state.bp_edit_url.clone();
    let status_input = state.bp_edit_status.clone();
    let body_input = state.bp_edit_body.clone();
    let mono = cx.theme().mono_font_family.clone();

    let active_bp = active_id
        .as_deref()
        .and_then(|id| pending.iter().find(|bp| bp.id == id))
        .or_else(|| pending.first())
        .cloned();

    v_flex()
        .id("mitm-bp-panel")
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(hairline)
        .bg(appearance::well_background(cx))
        .child(
            section_bar(cx)
                .child(div().child(tr(lang, "mitm.bp.panel_title")))
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("mitm-bp-refresh")
                                .ghost()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .label(tr(lang, "mitm.action.refresh"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.refresh_pending_breakpoints(cx);
                                    });
                                })),
                        )
                        .child(
                            Button::new("mitm-bp-close")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.show_breakpoints_panel = false;
                                        cx.notify();
                                    });
                                })),
                        ),
                ),
        )
        .child(if pending.is_empty() {
            div()
                .px(px(16.))
                .py(px(14.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "mitm.bp.empty"))
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .max_h(px(230.))
                .overflow_hidden()
                .child(
                    div()
                        .id("mitm-bp-list")
                        .w(px(240.))
                        .h_full()
                        .border_r_1()
                        .border_color(hairline)
                        .overflow_y_scrollbar()
                        .child(v_flex().w_full().children(pending.into_iter().map(|bp| {
                            let is_active = active_bp
                                .as_ref()
                                .is_some_and(|current| current.id == bp.id);
                            let bp_for_click = bp.clone();
                            let stage_color = if bp.stage == "response" {
                                cx.theme().chart_2
                            } else {
                                cx.theme().warning
                            };
                            div()
                                .id(SharedString::from(format!("mitm-bp-item-{}", bp.id)))
                                .px(px(12.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(hairline.opacity(0.6))
                                .cursor_pointer()
                                .when(is_active, |el| el.bg(cx.theme().list_active))
                                .hover(|el| el.bg(cx.theme().list_hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let bp = bp_for_click.clone();
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.active_bp_id = Some(bp.id.clone());
                                        page.bp_edit_method.update(cx, |i, cx| {
                                            i.set_value(bp.method.clone(), window, cx)
                                        });
                                        page.bp_edit_url.update(cx, |i, cx| {
                                            i.set_value(bp.url.clone(), window, cx)
                                        });
                                        page.bp_edit_status.update(cx, |i, cx| {
                                            let s = if bp.status > 0 {
                                                bp.status.to_string()
                                            } else {
                                                String::new()
                                            };
                                            i.set_value(s, window, cx)
                                        });
                                        page.bp_edit_body.update(cx, |i, cx| {
                                            i.set_value(
                                                bp.body.clone().unwrap_or_default(),
                                                window,
                                                cx,
                                            )
                                        });
                                        cx.notify();
                                    });
                                }))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(semantic_pill(
                                            bp.stage.to_ascii_uppercase(),
                                            stage_color,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .font_semibold()
                                                .child(bp.method),
                                        ),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .truncate()
                                        .font_family(mono.clone())
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(bp.url),
                                )
                        }))),
                )
                .when_some(active_bp, |row, bp| {
                    let bp_id_resume = bp.id.clone();
                    let bp_id_abort = bp.id.clone();
                    let is_response = bp.stage == "response";
                    let body_editable = bp.body_editable;
                    row.child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .p(px(12.))
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div().w(px(86.)).child(Input::new(&method_input).small()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&url_input).small()),
                                    )
                                    .when(is_response, |el| {
                                        el.child(
                                            div()
                                                .w(px(74.))
                                                .child(Input::new(&status_input).small()),
                                        )
                                    }),
                            )
                            .child(
                                Textarea::new(&body_input)
                                    .font_family(mono.clone())
                                    .readonly(!body_editable)
                                    .h(px(88.)),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if !bp.deadline.is_empty() {
                                                i18n::fmt(
                                                    lang,
                                                    "mitm.bp.deadline",
                                                    &[("time", &bp.deadline)],
                                                )
                                            } else {
                                                String::new()
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Button::new("mitm-bp-abort")
                                                    .small()
                                                    .danger()
                                                    .disabled(busy)
                                                    .label(tr(lang, "mitm.bp.abort"))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            abort_breakpoint(
                                                                this,
                                                                bp_id_abort.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("mitm-bp-resume")
                                                    .small()
                                                    .primary()
                                                    .loading(busy)
                                                    .disabled(busy)
                                                    .label(tr(lang, "mitm.bp.resume"))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            resume_breakpoint(
                                                                this,
                                                                bp_id_resume.clone(),
                                                                is_response,
                                                                body_editable,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                })
                .into_any_element()
        })
        .into_any_element()
}

fn render_compose_panel(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let method_input = state.compose_method.clone();
    let url_input = state.compose_url.clone();
    let headers_input = state.compose_headers.clone();
    let body_input = state.compose_body.clone();
    let busy = state.compose_busy;
    let mono = cx.theme().mono_font_family.clone();

    v_flex()
        .id("mitm-compose-panel")
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(hairline)
        .bg(appearance::well_background(cx))
        .child(
            section_bar(cx)
                .child(div().child(tr(lang, "mitm.compose.title")))
                .child(
                    Button::new("mitm-compose-close")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mitm_page.update(cx, |page, cx| {
                                page.show_compose_panel = false;
                                cx.notify();
                            });
                        })),
                ),
        )
        .child(
            v_flex()
                .p(px(12.))
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().w(px(90.)).child(Input::new(&method_input).small()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&url_input).small()),
                        )
                        .child(
                            Button::new("mitm-compose-send")
                                .small()
                                .primary()
                                .loading(busy)
                                .disabled(busy)
                                .icon(IconName::Play)
                                .label(tr(lang, "mitm.compose.send"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    send_compose_request(this, window, cx);
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.compose.headers_label")),
                                )
                                .child(
                                    Textarea::new(&headers_input)
                                        .font_family(mono.clone())
                                        .h(px(76.)),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "mitm.compose.body_label")),
                                )
                                .child(Textarea::new(&body_input).font_family(mono).h(px(76.))),
                        ),
                ),
        )
        .into_any_element()
}

fn render_flow_list(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let query = state.flow_search.read(cx).value();
    let filtered: Vec<TapFlowSummary> = filter_flows(&state.flows, state.flow_kind, &query)
        .into_iter()
        .cloned()
        .collect();
    let selected_id = state.selected_flow_id;
    let mono = cx.theme().mono_font_family.clone();

    v_flex()
        .id("mitm-flow-list-pane")
        .debug_selector(|| "mitm-flow-list-pane".into())
        .w(relative(0.42))
        .min_w(px(300.))
        .h_full()
        .min_h_0()
        .border_r_1()
        .border_color(hairline)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(14.))
                .py(px(6.))
                .gap_2()
                .bg(cx.theme().muted)
                .border_b_1()
                .border_color(hairline)
                .text_size(px(11.))
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(div().w(px(46.)).child(tr(lang, "mitm.col.method")))
                .child(div().w(px(38.)).child(tr(lang, "mitm.col.status")))
                .child(div().flex_1().min_w_0().child(tr(lang, "mitm.col.request")))
                .child(
                    div()
                        .w(px(58.))
                        .text_right()
                        .child(tr(lang, "mitm.col.duration")),
                )
                .child(
                    div()
                        .w(px(58.))
                        .text_right()
                        .child(tr(lang, "mitm.col.size")),
                ),
        )
        .child(if filtered.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .child(EmptyState::new(
                    IconName::Inbox,
                    tr(lang, "mitm.flows.empty_title"),
                    tr(lang, "mitm.flows.empty_desc"),
                ))
                .into_any_element()
        } else {
            div()
                .id("mitm-flow-list-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(v_flex().w_full().children(filtered.into_iter().map(|flow| {
                    let flow_id = flow.id;
                    let active = selected_id == Some(flow_id);
                    let m_color = method_color(&flow.method, cx);
                    let s_color = status_color(flow.status, cx);
                    let status_text = if flow.status > 0 {
                        flow.status.to_string()
                    } else {
                        "—".to_owned()
                    };
                    let duration_text = format_duration_ms(flow.duration_ms);
                    let size_text = crate::format::bytes(flow.res_size.max(0) as u64);
                    let is_sse = flow.is_sse || flow.sse_event_count > 0;
                    let is_ws = flow.is_websocket || flow.ws_frame_count > 0;
                    let is_matched = !flow.matched_rules.is_empty();
                    let is_error = flow.status >= 400 || flow.status == 0;
                    let host = flow.host.clone();
                    let path = flow.path.clone();
                    let method = flow.method.clone();
                    let sse_count = flow.sse_event_count;
                    let ws_count = flow.ws_frame_count;

                    div()
                        .id(SharedString::from(format!("mitm-flow-row-{flow_id}")))
                        .relative()
                        .w_full()
                        .px(px(14.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(hairline.opacity(0.65))
                        .cursor_pointer()
                        .when(active, |el| el.bg(cx.theme().list_active))
                        .when(!active, |el| el.hover(|h| h.bg(cx.theme().list_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mitm_page
                                .update(cx, |page, cx| page.select_flow(flow_id, cx));
                        }))
                        .when(active, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .bottom_0()
                                    .w(px(3.))
                                    .bg(cx.theme().primary),
                            )
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap_2()
                                .child(
                                    div().w(px(46.)).flex_shrink_0().child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(m_color.opacity(if cx.theme().is_dark() {
                                                0.18
                                            } else {
                                                0.10
                                            }))
                                            .font_family(mono.clone())
                                            .text_size(px(10.5))
                                            .font_semibold()
                                            .text_color(m_color)
                                            .child(method),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(38.))
                                        .flex_shrink_0()
                                        .font_family(mono.clone())
                                        .font_features(appearance::tabular_nums())
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(s_color)
                                        .child(status_text),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
                                        .child(
                                            h_flex()
                                                .min_w_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .font_semibold()
                                                        .child(host),
                                                )
                                                .when(is_sse, |row| {
                                                    row.child(semantic_pill(
                                                        format!("SSE · {sse_count}"),
                                                        cx.theme().primary,
                                                        cx,
                                                    ))
                                                })
                                                .when(is_ws, |row| {
                                                    row.child(semantic_pill(
                                                        format!("WS · {ws_count}"),
                                                        cx.theme().chart_2,
                                                        cx,
                                                    ))
                                                })
                                                .when(is_matched, |row| {
                                                    row.child(semantic_pill(
                                                        tr(lang, "mitm.badge.rewritten"),
                                                        cx.theme().warning,
                                                        cx,
                                                    ))
                                                })
                                                .when(is_error && !is_sse && !is_ws, |row| {
                                                    row.child(semantic_pill(
                                                        tr(lang, "mitm.badge.error"),
                                                        cx.theme().danger,
                                                        cx,
                                                    ))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono.clone())
                                                .text_size(px(11.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(path),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(58.))
                                        .flex_shrink_0()
                                        .text_right()
                                        .font_family(mono.clone())
                                        .font_features(appearance::tabular_nums())
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(duration_text),
                                )
                                .child(
                                    div()
                                        .w(px(58.))
                                        .flex_shrink_0()
                                        .text_right()
                                        .font_family(mono.clone())
                                        .font_features(appearance::tabular_nums())
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(size_text),
                                ),
                        )
                })))
                .into_any_element()
        })
        .into_any_element()
}

fn render_inspector(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let state = view.mitm_page.read(cx);
    let selected_summary = state
        .selected_flow_id
        .and_then(|id| state.flows.iter().find(|flow| flow.id == id))
        .cloned();

    let Some(summary) = selected_summary else {
        return div()
            .id("mitm-inspector-empty")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .px_6()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "mitm.inspector.empty")),
            )
            .into_any_element();
    };

    let detail = state.selected_detail.clone();
    let detail_loading = state.detail_loading;
    let detail_error = state.detail_error.clone();
    let active_tab = state.inspector_tab;
    let is_sse = summary.is_sse || summary.sse_event_count > 0;
    let is_ws = summary.is_websocket || summary.ws_frame_count > 0;
    let full_url = format!("{}://{}{}", summary.scheme, summary.host, summary.path);
    let flow_id = summary.id;
    let mono = cx.theme().mono_font_family.clone();

    let mut sub_tabs = vec![
        (
            InspectorTab::Overview,
            "mitm-insp-overview",
            "mitm.inspector.overview",
        ),
        (
            InspectorTab::Request,
            "mitm-insp-req",
            "mitm.inspector.request",
        ),
        (
            InspectorTab::Response,
            "mitm-insp-res",
            "mitm.inspector.response",
        ),
    ];
    if is_sse {
        sub_tabs.push((InspectorTab::Sse, "mitm-insp-sse", "mitm.inspector.sse"));
    }
    if is_ws {
        sub_tabs.push((InspectorTab::Ws, "mitm-insp-ws", "mitm.inspector.ws"));
    }

    let replay_summary = summary.clone();
    let replay_detail = detail.clone();
    let replay_body = state.req_body_text.clone();
    let edit_summary = summary.clone();
    let edit_detail = detail.clone();
    let edit_body = state.req_body_text.clone();
    let req_body_text = state.req_body_text.clone();
    let req_body_has_more = state.req_body_has_more;
    let req_body_truncated = state.req_body_truncated;
    let req_body_loading = state.req_body_loading;
    let req_body_decode_error = state.req_body_decode_error.clone();
    let res_body_text = state.res_body_text.clone();
    let res_body_has_more = state.res_body_has_more;
    let res_body_truncated = state.res_body_truncated;
    let res_body_loading = state.res_body_loading;
    let res_body_decode_error = state.res_body_decode_error.clone();
    let ws_frames = state.ws_frames.clone();
    let ws_has_more = state.ws_next_after_seq.is_some();
    let ws_loading = state.ws_loading;

    let tab_body = if let Some(error) = detail_error {
        div()
            .p(px(16.))
            .child(Alert::error("mitm-detail-error", error))
            .into_any_element()
    } else if detail_loading && detail.is_none() {
        div()
            .p(px(16.))
            .child(crate::pages::skeleton_rows(6))
            .into_any_element()
    } else {
        match active_tab {
            InspectorTab::Overview => render_overview_tab(&summary, detail.as_ref(), lang, cx),
            InspectorTab::Request => render_message_tab(
                "request",
                detail.as_ref(),
                &summary,
                &req_body_text,
                req_body_has_more,
                req_body_truncated,
                req_body_loading,
                req_body_decode_error.as_deref(),
                lang,
                cx,
            ),
            InspectorTab::Response => render_message_tab(
                "response",
                detail.as_ref(),
                &summary,
                &res_body_text,
                res_body_has_more,
                res_body_truncated,
                res_body_loading,
                res_body_decode_error.as_deref(),
                lang,
                cx,
            ),
            InspectorTab::Sse => render_sse_tab(detail.as_ref(), lang, cx),
            InspectorTab::Ws => render_ws_tab(
                &ws_frames,
                ws_has_more,
                ws_loading,
                detail.as_ref().is_some_and(|d| d.ws_truncated),
                lang,
                cx,
            ),
        }
    };

    v_flex()
        .id("mitm-inspector-pane")
        .debug_selector(|| "mitm-inspector-pane".into())
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .child(
            v_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(14.))
                .py(px(10.))
                .gap_2()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .child(semantic_pill(
                            summary.method.clone(),
                            method_color(&summary.method, cx),
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .font_semibold()
                                .child(selectable_text(
                                    SharedString::from(format!("mitm-insp-url-{flow_id}")),
                                    full_url,
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .font_semibold()
                                        .text_color(status_color(summary.status, cx))
                                        .child(if summary.status > 0 {
                                            summary.status.to_string()
                                        } else {
                                            "—".to_owned()
                                        }),
                                )
                                .child(format!(
                                    "{} · {} · {}",
                                    summary.protocol,
                                    format_duration_ms(summary.duration_ms),
                                    crate::format::bytes(summary.res_size.max(0) as u64)
                                )),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Button::new("mitm-copy-curl")
                                        .debug_selector(|| "mitm-copy-curl".into())
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .label(tr(lang, "mitm.inspector.copy_curl"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            copy_flow_curl(this, flow_id, cx);
                                        })),
                                )
                                .child(
                                    Button::new("mitm-replay-flow")
                                        .debug_selector(|| "mitm-replay-flow".into())
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RotateCw)
                                        .label(tr(lang, "mitm.inspector.replay"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            replay_flow(
                                                this,
                                                replay_summary.clone(),
                                                replay_detail.clone(),
                                                replay_body.clone(),
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("mitm-edit-replay")
                                        .ghost()
                                        .xsmall()
                                        .label(tr(lang, "mitm.inspector.edit_replay"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            prefill_compose_from_flow(
                                                this,
                                                &edit_summary,
                                                edit_detail.as_ref(),
                                                &edit_body,
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(12.))
                .py(px(6.))
                .gap_1()
                .bg(cx.theme().muted)
                .border_b_1()
                .border_color(hairline)
                .children(sub_tabs.into_iter().map(|(tab, id, label_key)| {
                    let active = active_tab == tab;
                    Button::new(id)
                        .debug_selector(move || id.into())
                        .ghost()
                        .xsmall()
                        .h(px(24.))
                        .px_2p5()
                        .rounded(px(6.))
                        .label(tr(lang, label_key))
                        .selected(active)
                        .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                        .when(active, |btn| {
                            btn.bg(cx.theme().group_box)
                                .text_color(cx.theme().accent_foreground)
                                .shadow(appearance::elevated_pill_shadows(cx))
                                .font_medium()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mitm_page.update(cx, |page, cx| {
                                page.inspector_tab = tab;
                                if tab == InspectorTab::Ws
                                    && page.ws_frames.is_empty()
                                    && !page.ws_loading
                                {
                                    page.load_more_ws_frames(cx);
                                }
                                cx.notify();
                            });
                        }))
                })),
        )
        .child(
            div()
                .id("mitm-inspector-body-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(tab_body),
        )
        .into_any_element()
}

fn render_overview_tab(
    summary: &TapFlowSummary,
    detail: Option<&TapFlowDetail>,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let mut rows: Vec<(String, String)> = vec![
        (
            tr(lang, "mitm.overview.url").to_owned(),
            format!("{}://{}{}", summary.scheme, summary.host, summary.path),
        ),
        (
            tr(lang, "mitm.overview.method").to_owned(),
            summary.method.clone(),
        ),
        (
            tr(lang, "mitm.overview.status").to_owned(),
            if summary.status > 0 {
                summary.status.to_string()
            } else {
                "—".to_owned()
            },
        ),
        (
            tr(lang, "mitm.overview.protocol").to_owned(),
            summary.protocol.clone(),
        ),
    ];
    if let Some(detail) = detail {
        if let Some(upstream) = detail.upstream_protocol.as_deref()
            && !upstream.is_empty()
        {
            rows.push((
                tr(lang, "mitm.overview.upstream_protocol").to_owned(),
                upstream.to_owned(),
            ));
        }
        rows.push((
            tr(lang, "mitm.overview.headers_timing").to_owned(),
            format_duration_ms(detail.headers_ms),
        ));
    }
    rows.push((
        tr(lang, "mitm.overview.total_duration").to_owned(),
        format_duration_ms(summary.duration_ms),
    ));
    rows.push((
        tr(lang, "mitm.overview.content_type").to_owned(),
        if summary.content_type.is_empty() {
            "—".to_owned()
        } else {
            summary.content_type.clone()
        },
    ));
    rows.push((
        tr(lang, "mitm.overview.sizes").to_owned(),
        format!(
            "↑ {} · ↓ {}",
            crate::format::bytes(summary.req_size.max(0) as u64),
            crate::format::bytes(summary.res_size.max(0) as u64)
        ),
    ));
    if !summary.created_at.is_empty() {
        rows.push((
            tr(lang, "mitm.overview.created_at").to_owned(),
            summary.created_at.clone(),
        ));
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_3()
        .when_some(detail.and_then(|d| d.error.clone()), |col, err| {
            col.child(Alert::error("mitm-flow-error", err))
        })
        .child(
            v_flex()
                .w_full()
                .children(rows.into_iter().enumerate().map(|(idx, (k, v))| {
                    h_flex()
                        .w_full()
                        .py(px(6.))
                        .gap_3()
                        .items_start()
                        .border_b_1()
                        .border_color(hairline.opacity(0.6))
                        .child(
                            div()
                                .w(px(124.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(k),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .child(selectable_text(
                                    SharedString::from(format!("mitm-ov-{}-{}", summary.id, idx)),
                                    v,
                                )),
                        )
                })),
        )
        .when(!summary.matched_rules.is_empty(), |col| {
            col.child(
                v_flex()
                    .gap_1p5()
                    .pt_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(tr(lang, "mitm.overview.matched_rules")),
                    )
                    .children(summary.matched_rules.iter().map(|hit| {
                        h_flex()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(cx.theme().muted)
                            .border_1()
                            .border_color(hairline.opacity(0.7))
                            .gap_2()
                            .items_center()
                            .child(semantic_pill(hit.group.clone(), cx.theme().warning, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .child(hit.action.clone()),
                            )
                    })),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_message_tab(
    side: &'static str,
    detail: Option<&TapFlowDetail>,
    summary: &TapFlowSummary,
    body_text: &str,
    has_more: bool,
    truncated: bool,
    loading: bool,
    decode_error: Option<&str>,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let (headers, trailers, captured_size, body_ref_truncated) = match detail {
        Some(detail) if side == "request" => (
            &detail.request_headers,
            &detail.request_trailers,
            detail.request_body.captured_size,
            detail.request_body.truncated,
        ),
        Some(detail) => (
            &detail.response_headers,
            &detail.response_trailers,
            detail.response_body.captured_size,
            detail.response_body.truncated,
        ),
        None => {
            return div()
                .p(px(14.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "mitm.inspector.loading"))
                .into_any_element();
        }
    };

    let content_type = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, vals)| vals.first())
        .map(String::as_str)
        .unwrap_or(summary.content_type.as_str());
    let formatted_body = format_body_for_display(body_text, content_type);
    let copy_body_text = formatted_body.clone();

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_3()
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_semibold()
                        .child(tr(lang, "mitm.inspector.headers")),
                )
                .child(render_headers_table(
                    headers,
                    &format!("mitm-hdr-{side}-{}", summary.id),
                    hairline,
                    &mono,
                    lang,
                    cx,
                )),
        )
        .when(!trailers.is_empty(), |col| {
            col.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(tr(lang, "mitm.inspector.trailers")),
                    )
                    .child(render_headers_table(
                        trailers,
                        &format!("mitm-trl-{side}-{}", summary.id),
                        hairline,
                        &mono,
                        lang,
                        cx,
                    )),
            )
        })
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .child(tr(lang, "mitm.inspector.body")),
                                )
                                .when(captured_size > 0, |row| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(crate::format::bytes(captured_size as u64)),
                                    )
                                })
                                .when(truncated || body_ref_truncated, |row| {
                                    row.child(semantic_pill(
                                        tr(lang, "mitm.inspector.truncated"),
                                        cx.theme().warning,
                                        cx,
                                    ))
                                }),
                        )
                        .when(!formatted_body.is_empty(), |row| {
                            row.child(
                                Button::new(SharedString::from(format!("mitm-copy-body-{side}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Copy)
                                    .label(tr(lang, "mitm.action.copy"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_body_text.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(this.lang(), "common.copied")),
                                            cx,
                                        );
                                    })),
                            )
                        }),
                )
                .when_some(decode_error, |col, err| {
                    col.child(Alert::warning(
                        SharedString::from(format!("mitm-decode-err-{side}")),
                        err.to_owned(),
                    ))
                })
                .child(if formatted_body.is_empty() {
                    div()
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(cx.theme().muted)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "mitm.inspector.no_body"))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .p(px(10.))
                        .rounded(px(7.))
                        .bg(cx.theme().muted)
                        .border_1()
                        .border_color(hairline.opacity(0.65))
                        .font_family(mono)
                        .text_size(px(11.5))
                        .child(selectable_text(
                            SharedString::from(format!(
                                "mitm-body-{side}-{}-{}",
                                summary.id,
                                formatted_body.len()
                            )),
                            formatted_body,
                        ))
                        .into_any_element()
                })
                .when(has_more, |col| {
                    col.child(
                        h_flex().pt_1().child(
                            Button::new(SharedString::from(format!("mitm-load-more-{side}")))
                                .outline()
                                .small()
                                .loading(loading)
                                .disabled(loading)
                                .label(tr(lang, "mitm.inspector.load_more"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mitm_page
                                        .update(cx, |page, cx| page.load_more_body(side, cx));
                                })),
                        ),
                    )
                }),
        )
        .into_any_element()
}

fn render_headers_table(
    headers: &BTreeMap<String, Vec<String>>,
    id_prefix: &str,
    hairline: Hsla,
    mono: &SharedString,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    if headers.is_empty() {
        return div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.inspector.no_headers"))
            .into_any_element();
    }
    let mut rows = Vec::new();
    for (idx, (key, values)) in headers.iter().enumerate() {
        let joined = values.join(", ");
        rows.push(
            h_flex()
                .w_full()
                .py(px(4.))
                .gap_2()
                .items_start()
                .border_b_1()
                .border_color(hairline.opacity(0.55))
                .font_family(mono.clone())
                .text_size(px(11.5))
                .child(
                    div()
                        .w(px(140.))
                        .flex_shrink_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(key.clone()),
                )
                .child(div().flex_1().min_w_0().child(selectable_text(
                    SharedString::from(format!("{id_prefix}-{idx}")),
                    joined,
                ))),
        );
    }
    v_flex().w_full().children(rows).into_any_element()
}

fn render_sse_tab(detail: Option<&TapFlowDetail>, lang: Lang, cx: &App) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();
    let Some(detail) = detail else {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.inspector.loading"))
            .into_any_element();
    };

    if detail.sse_events.is_empty() {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.sse.empty"))
            .into_any_element();
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_2()
        .when(detail.sse_truncated, |col| {
            col.child(Alert::info(
                "mitm-sse-truncated",
                tr(lang, "mitm.sse.truncated_notice"),
            ))
        })
        .children(detail.sse_events.iter().enumerate().map(|(idx, ev)| {
            let event_name = if ev.event.is_empty() {
                "message"
            } else {
                ev.event.as_str()
            };
            let formatted = format_body_for_display(&ev.data, "application/json");
            v_flex()
                .w_full()
                .p(px(10.))
                .rounded(px(7.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(hairline.opacity(0.75))
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .child(format!("+{} ms", ev.offset_ms)),
                                )
                                .child(semantic_pill(event_name.to_owned(), cx.theme().primary, cx))
                                .when_some(ev.id.clone(), |row, id| {
                                    row.child(
                                        div().font_family(mono.clone()).child(format!("id: {id}")),
                                    )
                                }),
                        )
                        .when(ev.truncated, |row| {
                            row.child(semantic_pill(
                                tr(lang, "mitm.inspector.truncated"),
                                cx.theme().warning,
                                cx,
                            ))
                        }),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(11.5))
                        .child(selectable_text(
                            SharedString::from(format!("mitm-sse-ev-{}-{idx}", detail.summary.id)),
                            formatted,
                        )),
                )
        }))
        .into_any_element()
}

fn render_ws_tab(
    frames: &[crate::tap::TapWsFrame],
    has_more: bool,
    loading: bool,
    truncated: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let hairline = cx.theme().border;
    let mono = cx.theme().mono_font_family.clone();

    if frames.is_empty() && !loading {
        return div()
            .p(px(14.))
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "mitm.ws.empty"))
            .into_any_element();
    }

    v_flex()
        .w_full()
        .p(px(14.))
        .gap_2()
        .when(truncated, |col| {
            col.child(Alert::info(
                "mitm-ws-truncated",
                tr(lang, "mitm.ws.truncated_notice"),
            ))
        })
        .children(frames.iter().map(|frame| {
            let is_send = frame.direction.eq_ignore_ascii_case("send")
                || frame.direction.eq_ignore_ascii_case("outbound")
                || frame.direction.eq_ignore_ascii_case("client");
            let dir_label = if is_send {
                tr(lang, "mitm.ws.dir_send")
            } else {
                tr(lang, "mitm.ws.dir_recv")
            };
            let dir_color = if is_send {
                cx.theme().chart_2
            } else {
                cx.theme().primary
            };
            v_flex()
                .w_full()
                .p(px(9.))
                .rounded(px(7.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(hairline.opacity(0.75))
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .child(format!("#{}", frame.seq)),
                                )
                                .child(semantic_pill(dir_label, dir_color, cx))
                                .child(div().font_family(mono.clone()).child(frame.opcode.clone())),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .font_family(mono.clone())
                                .child(format!("+{} ms", frame.offset_ms))
                                .child(crate::format::bytes(frame.size.max(0) as u64)),
                        ),
                )
                .when(!frame.payload_preview.is_empty(), |card| {
                    card.child(div().font_family(mono.clone()).text_size(px(11.5)).child(
                        selectable_text(
                            SharedString::from(format!("mitm-ws-frame-{}", frame.seq)),
                            frame.payload_preview.clone(),
                        ),
                    ))
                })
        }))
        .when(has_more, |col| {
            col.child(
                h_flex().pt_1().child(
                    Button::new("mitm-ws-load-more")
                        .outline()
                        .small()
                        .loading(loading)
                        .disabled(loading)
                        .label(tr(lang, "mitm.ws.load_more"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mitm_page
                                .update(cx, |page, cx| page.load_more_ws_frames(cx));
                        })),
                ),
            )
        })
        .into_any_element()
}

fn copy_flow_curl(view: &mut MainView, flow_id: i64, cx: &mut Context<MainView>) {
    let Some(Ok(client)) = view.mitm_page.read(cx).current_client() else {
        return;
    };
    let lang = view.lang();
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.get_curl(flow_id) })
            .await;
        let _ = view.update_in(cx, |_, window, cx| match result {
            Ok(curl) => {
                cx.write_to_clipboard(ClipboardItem::new_string(curl));
                window.push_notification(
                    Notification::success(tr(lang, "mitm.toast.curl_copied")),
                    cx,
                );
            }
            Err(error) => {
                window.push_notification(Notification::error(error.message), cx);
            }
        });
    })
    .detach();
}

fn replay_flow(
    view: &mut MainView,
    summary: TapFlowSummary,
    detail: Option<TapFlowDetail>,
    body: String,
    cx: &mut Context<MainView>,
) {
    let Some(Ok(client)) = view.mitm_page.read(cx).current_client() else {
        return;
    };
    let lang = view.lang();
    let url = format!("{}://{}{}", summary.scheme, summary.host, summary.path);
    let headers = detail.map(|d| d.request_headers);
    let request = TapComposeRequest {
        url,
        method: Some(summary.method),
        headers,
        body: (!body.is_empty()).then_some(body),
    };
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.compose(&request) })
            .await;
        let _ = view.update_in(cx, |_, window, cx| match result {
            Ok(_) => {
                window
                    .push_notification(Notification::success(tr(lang, "mitm.toast.replayed")), cx);
            }
            Err(error) => {
                window.push_notification(Notification::error(error.message), cx);
            }
        });
    })
    .detach();
}

fn prefill_compose_from_flow(
    view: &mut MainView,
    summary: &TapFlowSummary,
    detail: Option<&TapFlowDetail>,
    body: &str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let url = format!("{}://{}{}", summary.scheme, summary.host, summary.path);
    let headers_text = detail
        .map(|d| format_headers_for_edit(&d.request_headers))
        .unwrap_or_default();
    let method = summary.method.clone();
    let body_text = body.to_owned();
    view.mitm_page.update(cx, |page, cx| {
        page.show_compose_panel = true;
        page.show_breakpoints_panel = false;
        page.compose_method
            .update(cx, |i, cx| i.set_value(method, window, cx));
        page.compose_url
            .update(cx, |i, cx| i.set_value(url, window, cx));
        page.compose_headers
            .update(cx, |i, cx| i.set_value(headers_text, window, cx));
        page.compose_body
            .update(cx, |i, cx| i.set_value(body_text, window, cx));
        cx.notify();
    });
}

fn send_compose_request(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let (client, request) = {
        let page = view.mitm_page.read(cx);
        let url = page.compose_url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            window.push_notification(
                Notification::error(tr(lang, "mitm.compose.url_required")),
                cx,
            );
            return;
        }
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        let method_raw = page.compose_method.read(cx).value().trim().to_uppercase();
        let method = if method_raw.is_empty() {
            "GET".to_owned()
        } else {
            method_raw
        };
        let headers = parse_header_lines(&page.compose_headers.read(cx).value());
        let body_raw = page.compose_body.read(cx).value().to_string();
        let request = TapComposeRequest {
            url,
            method: Some(method),
            headers: (!headers.is_empty()).then_some(headers),
            body: (!body_raw.is_empty()).then_some(body_raw),
        };
        (client, request)
    };
    let expected_session = view.mitm_page.read(cx).session_gen();
    view.mitm_page.update(cx, |page, cx| {
        page.compose_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.compose(&request) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.compose_busy = false;
                cx.notify();
            });
            match result {
                Ok(_) => {
                    window.push_notification(
                        Notification::success(tr(lang, "mitm.toast.replayed")),
                        cx,
                    );
                }
                Err(error) => {
                    window.push_notification(Notification::error(error.message), cx);
                }
            }
        });
    })
    .detach();
}

fn resume_breakpoint(
    view: &mut MainView,
    id: String,
    is_response: bool,
    body_editable: bool,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let (client, edit) = {
        let page = view.mitm_page.read(cx);
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        let method = page.bp_edit_method.read(cx).value().trim().to_owned();
        let url = page.bp_edit_url.read(cx).value().trim().to_owned();
        let status = page
            .bp_edit_status
            .read(cx)
            .value()
            .trim()
            .parse::<i32>()
            .ok();
        let body = body_editable.then(|| page.bp_edit_body.read(cx).value().to_string());
        let edit = TapBreakpointEdit {
            method: (!is_response && !method.is_empty()).then_some(method),
            url: (!is_response && !url.is_empty()).then_some(url),
            headers: None,
            body,
            status: is_response.then_some(status).flatten(),
        };
        (client, edit)
    };
    let expected_session = view.mitm_page.read(cx).session_gen();
    view.mitm_page.update(cx, |page, cx| {
        page.bp_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.resume_breakpoint(&id, &edit) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.bp_busy = false;
                page.refresh_pending_breakpoints(cx);
                cx.notify();
            });
            match result {
                Ok(()) => {
                    window.push_notification(Notification::success(tr(lang, "mitm.bp.resumed")), cx)
                }
                Err(error) => window.push_notification(Notification::error(error.message), cx),
            }
        });
    })
    .detach();
}

fn abort_breakpoint(view: &mut MainView, id: String, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let (client, expected_session) = {
        let page = view.mitm_page.read(cx);
        let Some(Ok(client)) = page.current_client() else {
            return;
        };
        (client, page.session_gen())
    };
    view.mitm_page.update(cx, |page, cx| {
        page.bp_busy = true;
        cx.notify();
    });
    cx.spawn(async move |view, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { client.abort_breakpoint(&id) })
            .await;
        let _ = view.update_in(cx, |this, window, cx| {
            if this.mitm_page.read(cx).session_gen() != expected_session {
                return;
            }
            this.mitm_page.update(cx, |page, cx| {
                page.bp_busy = false;
                page.refresh_pending_breakpoints(cx);
                cx.notify();
            });
            match result {
                Ok(()) => {
                    window.push_notification(Notification::info(tr(lang, "mitm.bp.aborted")), cx)
                }
                Err(error) => window.push_notification(Notification::error(error.message), cx),
            }
        });
    })
    .detach();
}
