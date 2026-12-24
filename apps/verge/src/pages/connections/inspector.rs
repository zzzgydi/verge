use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
#[cfg(not(test))]
use std::time::Instant;

use crate::{
    appearance::{self, metrics},
    domain::{Connection, ConnectionPinCandidates},
    format,
    i18n::{self, Lang, tr},
    pages::components::tag_pill,
    ui::UiAction,
    view::MainView,
};

use super::{
    ConnectionGroup, ConnectionOutboundKind, ConnectionSelection, ConnectionTab, RadarGroupBy,
    cards::{
        bandwidth_share_bar, chain_pill, connection_host_port, connection_rule, connection_target,
        outbound_badge, outbound_color, outbound_kind, protocol_badge,
    },
};

const INSPECTOR_OPEN_DURATION_MS: f64 = 190.0;
const INSPECTOR_CLOSE_DURATION_MS: f64 = 150.0;

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_out_quad(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv
}

/// Interruptible, zero-idle-CPU transition state for the docked right live inspector.
pub struct InspectorPanelState {
    #[cfg(not(test))]
    epoch: Instant,
    user_open: bool,
    target_open: bool,
    progress: f32,
    from_progress: f32,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl Default for InspectorPanelState {
    fn default() -> Self {
        Self {
            #[cfg(not(test))]
            epoch: Instant::now(),
            user_open: true,
            target_open: true,
            progress: 1.0,
            from_progress: 1.0,
            started_at_ms: 0.0,
            duration_ms: 0.0,
            animating: false,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }
}

impl InspectorPanelState {
    fn now_ms(&self) -> f64 {
        #[cfg(test)]
        {
            self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            self.epoch.elapsed().as_secs_f64() * 1000.0
        }
    }

    pub fn is_effectively_open(&self) -> bool {
        self.target_open
    }

    pub fn progress(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    #[cfg(test)]
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    pub fn toggle(&mut self, narrow: bool, reduce_motion: bool) -> bool {
        self.user_open = !self.user_open;
        if narrow {
            self.snap_closed()
        } else {
            self.set_target(self.user_open, reduce_motion)
        }
    }

    pub fn sync_viewport(&mut self, narrow: bool, reduce_motion: bool) {
        if narrow {
            self.snap_closed();
        } else if self.target_open != self.user_open {
            self.set_target(self.user_open, reduce_motion);
        }
    }

    fn set_target(&mut self, open: bool, reduce_motion: bool) -> bool {
        let now_ms = self.now_ms();
        self.sample_at(now_ms, reduce_motion);
        let target_val = if open { 1.0 } else { 0.0 };
        if reduce_motion {
            let changed = self.target_open != open
                || (self.progress - target_val).abs() > 0.0001
                || self.animating;
            self.target_open = open;
            self.progress = target_val;
            self.from_progress = target_val;
            self.duration_ms = 0.0;
            self.animating = false;
            return changed;
        }
        if self.target_open == open {
            return false;
        }
        self.target_open = open;
        self.from_progress = self.progress;
        let delta = (target_val - self.progress).abs();
        if delta <= 0.0001 {
            self.progress = target_val;
            self.duration_ms = 0.0;
            self.animating = false;
            return false;
        }
        let base_ms = if open {
            INSPECTOR_OPEN_DURATION_MS
        } else {
            INSPECTOR_CLOSE_DURATION_MS
        };
        self.duration_ms = (base_ms * delta as f64).max(16.0);
        self.started_at_ms = now_ms;
        self.animating = true;
        true
    }

    fn sample_at(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        let target_val = if self.target_open { 1.0 } else { 0.0 };
        if reduce_motion {
            self.progress = target_val;
            self.from_progress = target_val;
            self.animating = false;
            return false;
        }
        if !self.animating {
            return false;
        }
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        if t >= 1.0 {
            self.progress = target_val;
            self.from_progress = target_val;
            self.animating = false;
            return false;
        }
        let eased = if self.target_open {
            ease_out_cubic(t)
        } else {
            ease_out_quad(t)
        };
        self.progress = self.from_progress + (target_val - self.from_progress) * eased;
        true
    }

    fn snap_closed(&mut self) -> bool {
        let changed = self.target_open || self.progress > 0.001 || self.animating;
        self.target_open = false;
        self.progress = 0.0;
        self.from_progress = 0.0;
        self.duration_ms = 0.0;
        self.animating = false;
        changed
    }

    /// Immediately settles any running transition (called on window blur or navigating away).
    pub fn settle_to_target(&mut self) -> bool {
        if !self.animating {
            return false;
        }
        let target_val = if self.target_open { 1.0 } else { 0.0 };
        self.progress = target_val;
        self.from_progress = target_val;
        self.duration_ms = 0.0;
        self.animating = false;
        true
    }

    pub fn begin_frame(&mut self, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        if !self.sample_at(now_ms, reduce_motion) {
            return;
        }
        #[cfg(test)]
        {
            self.frames_requested += 1;
        }
        window.request_animation_frame();
    }

    #[cfg(test)]
    pub fn advance_test_time_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub fn reset_frames_requested(&mut self) {
        self.frames_requested = 0;
    }
}

enum InspectorSubject {
    Group {
        group: Box<ConnectionGroup>,
        rep_connection: Option<Box<Connection>>,
        tab: ConnectionTab,
        is_host_group: bool,
    },
    Connection {
        connection: Box<Connection>,
        rate: (u64, u64),
        closed_at: Option<i64>,
        tab: ConnectionTab,
    },
    Empty,
}

pub(super) fn render_inspector(
    view: &MainView,
    progress: f32,
    cx: &mut Context<MainView>,
) -> Option<AnyElement> {
    let progress = progress.clamp(0.0, 1.0);
    if progress <= 0.001 {
        return None;
    }
    let lang = view.lang();
    let hairline = cx.theme().border;
    let subject = {
        let table = view.connections_table.read(cx);
        let d = table.delegate();
        let is_host_group = match d.layout {
            super::ConnectionLayout::Radar => d.radar_group_by == RadarGroupBy::Host,
            super::ConnectionLayout::Stream => d.stream_group_by == super::ConnectionGroupBy::Host,
            super::ConnectionLayout::Table => false,
        };
        match d.selected.as_ref() {
            Some(ConnectionSelection::Group(key)) => {
                if let Some(group) = d.card_groups.iter().find(|g| &g.key == key) {
                    let rep_connection = group
                        .representative_entry
                        .and_then(|ix| d.entry(ix))
                        .map(|(conn, _, _)| Box::new(conn.clone()));
                    InspectorSubject::Group {
                        group: Box::new(group.clone()),
                        rep_connection,
                        tab: d.tab,
                        is_host_group,
                    }
                } else {
                    InspectorSubject::Empty
                }
            }
            Some(ConnectionSelection::Connection(id)) => {
                if let Some((connection, rate, closed_at)) = d.find_visible_connection(id) {
                    InspectorSubject::Connection {
                        connection: Box::new(connection.clone()),
                        rate,
                        closed_at,
                        tab: d.tab,
                    }
                } else {
                    InspectorSubject::Empty
                }
            }
            None => InspectorSubject::Empty,
        }
    };

    let inner = match subject {
        InspectorSubject::Group {
            group,
            rep_connection,
            tab,
            is_host_group,
        } => render_group_inspector(
            view,
            *group,
            rep_connection.map(|c| *c),
            tab,
            is_host_group,
            lang,
            hairline,
            cx,
        ),
        InspectorSubject::Connection {
            connection,
            rate,
            closed_at,
            tab,
        } => {
            render_connection_inspector(view, *connection, rate, closed_at, tab, lang, hairline, cx)
        }
        InspectorSubject::Empty => render_empty_inspector(lang, cx),
    };

    let width = metrics::CONNECTIONS_INSPECTOR_WIDTH;
    Some(
        div()
            .debug_selector(|| "connections-inspector".into())
            .w(px(width * progress))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .border_l_1()
            .border_color(hairline)
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .w(px(width))
                    .h_full()
                    .min_h_0()
                    .opacity(progress)
                    .child(inner),
            )
            .into_any_element(),
    )
}

fn render_empty_inspector(lang: Lang, cx: &App) -> AnyElement {
    v_flex()
        .debug_selector(|| "connections-inspector-empty".into())
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .px_6()
        .gap_2()
        .child(
            Icon::new(IconName::Network)
                .size(px(22.))
                .text_color(cx.theme().muted_foreground.opacity(0.65)),
        )
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(tr(lang, "connections.inspector.empty_title")),
        )
        .child(
            div()
                .text_xs()
                .text_center()
                .whitespace_normal()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "connections.inspector.empty_desc")),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_group_inspector(
    view: &MainView,
    group: ConnectionGroup,
    rep_connection: Option<Connection>,
    tab: ConnectionTab,
    is_host_group: bool,
    lang: Lang,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let is_active = tab == ConnectionTab::Active;
    let count = group.items.len();
    let count_text = i18n::fmt(
        lang,
        if is_active {
            "connections.inspector.active_count"
        } else {
            "connections.inspector.closed_count"
        },
        &[("count", &count.to_string())],
    );
    let pct = (group.share_ratio * 100.0).round() as u32;
    let bar_color = outbound_color(group.outbound, cx);
    let title_tip = group.title.clone();
    let can_pin = group.can_pin && rep_connection.is_some();
    let active_ids = group.active_ids.clone();
    let close_all_label = i18n::fmt(
        lang,
        "connections.inspector.close_group_all",
        &[("count", &active_ids.len().to_string())],
    );
    let pin_label = tr(
        lang,
        if is_host_group {
            "connections.inspector.pin_domain"
        } else {
            "connections.pin_route"
        },
    );

    v_flex()
        .debug_selector(|| "connections-inspector-group".into())
        .flex_1()
        .size_full()
        .min_h_0()
        .child(
            v_flex()
                .flex_shrink_0()
                .px_4()
                .py_3()
                .gap_1p5()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "connections.inspector.group_eyebrow")),
                        )
                        .child(outbound_badge(group.outbound, lang, cx)),
                )
                .child(
                    div()
                        .id("inspector-group-title")
                        .w_full()
                        .truncate()
                        .text_size(px(15.))
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(group.title.clone())
                        .tooltip(move |window, cx| {
                            Tooltip::new(title_tip.clone()).build(window, cx)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().muted_foreground)
                        .child(count_text),
                ),
        )
        .child(
            v_flex()
                .flex_shrink_0()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .w_full()
                        .border_b_1()
                        .border_color(hairline)
                        .child(metric_cell(
                            tr(lang, "connections.summary.upload"),
                            if is_active {
                                format!("↑ {}", format::rate(group.upload_rate))
                            } else {
                                "—".into()
                            },
                            if is_active && group.upload_rate > 0 {
                                cx.theme().chart_2
                            } else {
                                cx.theme().muted_foreground
                            },
                            true,
                            hairline,
                            cx,
                        ))
                        .child(metric_cell(
                            tr(lang, "connections.summary.download"),
                            if is_active {
                                format!("↓ {}", format::rate(group.download_rate))
                            } else {
                                "—".into()
                            },
                            if is_active && group.download_rate > 0 {
                                cx.theme().chart_1
                            } else {
                                cx.theme().muted_foreground
                            },
                            false,
                            hairline,
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .child(metric_cell(
                            tr(lang, "connections.summary.total"),
                            format::bytes(group.upload.saturating_add(group.download)),
                            cx.theme().foreground,
                            true,
                            hairline,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .px_3p5()
                                .py_2p5()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(tr(lang, "connections.inspector.share")),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .font_features(appearance::tabular_nums())
                                                .text_color(cx.theme().foreground)
                                                .child(format!("{pct}%")),
                                        ),
                                )
                                .child(bandwidth_share_bar(group.share_ratio, bar_color, None, cx)),
                        ),
                ),
        )
        .child(
            v_flex()
                .id("connections-inspector-group-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px_4()
                .py_3()
                .gap_3p5()
                .child(inspector_section(
                    tr(lang, "connections.inspector.outbounds"),
                    if group.chains.is_empty() {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(group.chains.iter().enumerate().map(|(ix, chain)| {
                                let first_hop = chain.split(" → ").next().unwrap_or("");
                                let direct = chain.eq_ignore_ascii_case("direct")
                                    || chain == tr(lang, "connections.direct");
                                let is_ts = if let Some(detail) =
                                    view.state.proxies.proxies.get(first_hop)
                                {
                                    crate::domain::is_tailscale_proxy_kind(&detail.kind)
                                } else {
                                    first_hop.eq_ignore_ascii_case(crate::domain::TAILSCALE_PROXY)
                                };
                                let pill_outbound = if direct {
                                    ConnectionOutboundKind::Direct
                                } else if is_ts {
                                    ConnectionOutboundKind::Tailscale
                                } else {
                                    ConnectionOutboundKind::Proxy
                                };
                                chain_pill(
                                    SharedString::from(format!("insp-group-chain-{ix}")),
                                    chain.clone(),
                                    pill_outbound,
                                    cx,
                                )
                            }))
                            .into_any_element()
                    },
                    cx,
                ))
                .child(inspector_section(
                    tr(lang, "connections.inspector.processes"),
                    if group.processes.is_empty() {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "connections.unknown_process"))
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(
                                group
                                    .processes
                                    .iter()
                                    .map(|p| tag_pill(p.clone(), false, cx)),
                            )
                            .into_any_element()
                    },
                    cx,
                ))
                .child(inspector_section(
                    tr(lang, "connections.inspector.rules"),
                    if group.rules.is_empty() {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("—")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_1()
                            .children(group.rules.iter().map(|rule| {
                                div()
                                    .text_xs()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_color(cx.theme().foreground)
                                    .whitespace_normal()
                                    .child(rule.clone())
                            }))
                            .into_any_element()
                    },
                    cx,
                )),
        )
        .when(can_pin || (is_active && !active_ids.is_empty()), |panel| {
            panel.child(
                v_flex()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(hairline)
                    .when(can_pin, |actions| {
                        let conn = rep_connection.clone().unwrap();
                        actions.child(
                            Button::new("connections-inspector-pin")
                                .debug_selector(|| "connections-inspector-pin".into())
                                .w_full()
                                .small()
                                .primary()
                                .icon(IconName::Plus)
                                .label(pin_label)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.open_pin_route_dialog(conn.clone(), window, cx);
                                })),
                        )
                    })
                    .when(is_active && !active_ids.is_empty(), |actions| {
                        actions.child(
                            Button::new("connections-inspector-close-group")
                                .debug_selector(|| "connections-inspector-close-group".into())
                                .w_full()
                                .small()
                                .outline()
                                .text_color(cx.theme().danger)
                                .icon(IconName::Close)
                                .label(close_all_label)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.close_connection_group(&active_ids, cx);
                                })),
                        )
                    }),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_connection_inspector(
    view: &MainView,
    connection: Connection,
    rate: (u64, u64),
    closed_at: Option<i64>,
    tab: ConnectionTab,
    lang: Lang,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let is_active = tab == ConnectionTab::Active;
    let outbound = outbound_kind(&connection, Some(view.state.proxies.as_ref()));
    let protocol = if connection.network.is_empty() {
        "TCP".to_owned()
    } else {
        connection.network.to_ascii_uppercase()
    };
    let is_udp = protocol == "UDP";
    let host_port = connection_host_port(&connection);
    let target_copy = connection_target(&connection);
    let title_tip = if !connection.host.is_empty() && !connection.destination.is_empty() {
        format!("{} ({})", connection.host, connection.destination)
    } else {
        host_port.clone()
    };
    let rule_text = connection_rule(&connection);
    let process_text = if connection.process.is_empty() {
        tr(lang, "connections.unknown_process").to_owned()
    } else {
        connection.process.clone()
    };
    let duration = match closed_at {
        Some(end) => format::elapsed_between(&connection.start, end),
        None => format::elapsed_since(&connection.start),
    };
    let route_nodes: Vec<String> = if connection.chains.is_empty() {
        vec![tr(lang, "connections.direct").into()]
    } else {
        connection.chains.iter().rev().cloned().collect()
    };
    let can_pin = !ConnectionPinCandidates::from_connection(&connection).is_empty();
    let pin_conn = connection.clone();
    let close_id = connection.id.clone();
    let (up_rate, down_rate) = rate;

    v_flex()
        .debug_selector(|| "connections-inspector-connection".into())
        .flex_1()
        .size_full()
        .min_h_0()
        .child(
            v_flex()
                .flex_shrink_0()
                .px_4()
                .py_3()
                .gap_1p5()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(
                                            lang,
                                            "connections.inspector.connection_eyebrow",
                                        )),
                                )
                                .child(protocol_badge(&protocol, is_udp, cx)),
                        )
                        .child(outbound_badge(outbound, lang, cx)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id("inspector-conn-title")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.5))
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(host_port)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(title_tip.clone()).build(window, cx)
                                }),
                        )
                        .when(!target_copy.is_empty(), |row| {
                            row.child(
                                Button::new("inspector-copy-target")
                                    .icon(IconName::Copy)
                                    .tooltip(tr(lang, "connections.copy_target"))
                                    .accessibility_label(tr(lang, "connections.copy_target"))
                                    .xsmall()
                                    .ghost()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            target_copy.clone(),
                                        ));
                                    }),
                            )
                        }),
                ),
        )
        .child(
            v_flex()
                .flex_shrink_0()
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .w_full()
                        .border_b_1()
                        .border_color(hairline)
                        .child(metric_cell(
                            tr(lang, "connections.summary.upload"),
                            if is_active {
                                format!("↑ {}", format::rate(up_rate))
                            } else {
                                "—".into()
                            },
                            if is_active && up_rate > 0 {
                                cx.theme().chart_2
                            } else {
                                cx.theme().muted_foreground
                            },
                            true,
                            hairline,
                            cx,
                        ))
                        .child(metric_cell(
                            tr(lang, "connections.summary.download"),
                            if is_active {
                                format!("↓ {}", format::rate(down_rate))
                            } else {
                                "—".into()
                            },
                            if is_active && down_rate > 0 {
                                cx.theme().chart_1
                            } else {
                                cx.theme().muted_foreground
                            },
                            false,
                            hairline,
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .child(metric_cell(
                            tr(lang, "connections.summary.total"),
                            format!(
                                "↑ {} · ↓ {}",
                                format::bytes(connection.upload),
                                format::bytes(connection.download)
                            ),
                            cx.theme().foreground,
                            true,
                            hairline,
                            cx,
                        ))
                        .child(metric_cell(
                            tr(lang, "connections.duration"),
                            duration.unwrap_or_else(|| "—".into()),
                            cx.theme().foreground,
                            false,
                            hairline,
                            cx,
                        )),
                ),
        )
        .child(
            v_flex()
                .id("connections-inspector-conn-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px_4()
                .py_3()
                .gap_3p5()
                .child(inspector_section(
                    tr(lang, "connections.route"),
                    h_flex()
                        .gap_1()
                        .flex_wrap()
                        .items_center()
                        .children(route_nodes.iter().enumerate().flat_map(|(ix, node)| {
                            let mut parts: Vec<AnyElement> = Vec::new();
                            if ix > 0 {
                                parts.push(
                                    Icon::new(IconName::ArrowRight)
                                        .size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .into_any_element(),
                                );
                            }
                            let is_last = ix + 1 == route_nodes.len();
                            parts.push(if is_last {
                                chain_pill(
                                    SharedString::from(format!("insp-route-{ix}")),
                                    node.clone(),
                                    outbound,
                                    cx,
                                )
                                .into_any_element()
                            } else {
                                tag_pill(node.clone(), false, cx).into_any_element()
                            });
                            parts
                        }))
                        .into_any_element(),
                    cx,
                ))
                .child(inspector_section(
                    tr(lang, "connections.col.rule"),
                    div()
                        .text_xs()
                        .font_family(cx.theme().mono_font_family.clone())
                        .whitespace_normal()
                        .text_color(cx.theme().foreground)
                        .child(if rule_text.is_empty() {
                            "—".into()
                        } else {
                            rule_text
                        })
                        .into_any_element(),
                    cx,
                ))
                .child(inspector_section(
                    tr(lang, "connections.col.process"),
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(process_text)
                        .into_any_element(),
                    cx,
                ))
                .child(inspector_section(
                    tr(lang, "connections.inspector.endpoints"),
                    v_flex()
                        .gap_1()
                        .child(endpoint_row(
                            tr(lang, "connections.source"),
                            &connection.source,
                            cx,
                        ))
                        .child(endpoint_row(
                            tr(lang, "connections.col.target"),
                            &connection.destination,
                            cx,
                        ))
                        .when(!connection.start.is_empty(), |col| {
                            col.child(endpoint_row(
                                tr(lang, "connections.started"),
                                &connection.start,
                                cx,
                            ))
                        })
                        .into_any_element(),
                    cx,
                )),
        )
        .when(can_pin || (is_active && !close_id.is_empty()), |panel| {
            panel.child(
                v_flex()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(hairline)
                    .when(can_pin, |actions| {
                        actions.child(
                            Button::new("connections-inspector-pin")
                                .debug_selector(|| "connections-inspector-pin".into())
                                .w_full()
                                .small()
                                .primary()
                                .icon(IconName::Plus)
                                .label(tr(lang, "connections.inspector.pin_domain"))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.open_pin_route_dialog(pin_conn.clone(), window, cx);
                                })),
                        )
                    })
                    .when(is_active && !close_id.is_empty(), |actions| {
                        actions.child(
                            Button::new("connections-inspector-close")
                                .debug_selector(|| "connections-inspector-close".into())
                                .w_full()
                                .small()
                                .outline()
                                .text_color(cx.theme().danger)
                                .icon(IconName::Close)
                                .label(tr(lang, "connections.inspector.close_one"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.dispatch(UiAction::CloseConnection(close_id.clone()), cx);
                                })),
                        )
                    }),
            )
        })
        .into_any_element()
}

fn metric_cell(
    label: &'static str,
    value: String,
    value_color: Hsla,
    border_right: bool,
    hairline: Hsla,
    cx: &App,
) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .px_3p5()
        .py_2p5()
        .gap_0p5()
        .when(border_right, |cell| {
            cell.border_r_1().border_color(hairline)
        })
        .child(
            div()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(label),
        )
        .child(
            div()
                .text_xs()
                .font_semibold()
                .font_features(appearance::tabular_nums())
                .text_color(value_color)
                .truncate()
                .child(value),
        )
}

fn inspector_section(label: &'static str, content: AnyElement, cx: &App) -> Div {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            div()
                .text_size(px(11.))
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(content)
}

fn endpoint_row(label: &'static str, value: &str, cx: &App) -> Div {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_size(px(10.5))
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .text_color(cx.theme().foreground)
                .whitespace_normal()
                .child(if value.trim().is_empty() {
                    "—".to_owned()
                } else {
                    value.to_owned()
                }),
        )
}
